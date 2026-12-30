#!/usr/bin/env python3
"""
Pack OPRA headphone EQ data (`dist/database_v1.jsonl`) into featherplay's
offline binary format (`FPHQ` v1, raw DEFLATE level 9) and verify round-trip
frequency-response accuracy at 44.1, 48, and 96 kHz.

Source: https://github.com/opra-project/OPRA
Commit: 65bd1a0bb05c81f56f26cece3bb63324c730a5f5 (23 December 2026)

Usage:
    python3 pack.py <path/to/database_v1.jsonl> [output.fphq.deflate]

License: Creative Commons Attribution-ShareAlike 4.0 International
(https://creativecommons.org/licenses/by-sa/4.0/), matching OPRA's dataset
license (see NOTICE.md beside this script).
"""

import argparse
import hashlib
import json
import math
import re
import struct
import unicodedata
import zlib
from collections import Counter, defaultdict
from pathlib import Path

OPRA_REPO = "https://github.com/opra-project/OPRA"
OPRA_COMMIT = "65bd1a0bb05c81f56f26cece3bb63324c730a5f5"

ALLOWED_TYPES = {"peak_dip", "low_shelf", "high_shelf"}
TYPE_CODE = {"peak_dip": 0, "low_shelf": 1, "high_shelf": 2}
CODE_TYPE = {0: "peak_dip", 1: "low_shelf", 2: "high_shelf"}
SUBTYPE_CODE = {"over_the_ear": 0, "on_ear": 1, "in_ear": 2, "earbuds": 3}

VARIANT_RE = re.compile(
    r"(earpad|pad\b|pads\b|eartip|tip\b|tips\b|worn|fresh|foam|velour|leather|sheepskin|hybrid|dekoni|yaxi|brainwavz|"
    r"anc\s*off|passive|wired|wireless|bluetooth|transparency|ambient|mod\b|modded|vent|blocked|dampening|mesh|"
    r"sample\s*[0-9a-z]|preliminary|graphic\s*eq|octave\s*band|band\s*eq|samsung\s*eq|android\s*eq|5\s*band|"
    r"ciem|custom|nozzle|filter|module|switch|slider|step\s*\d|o'clock|ohm|resistor|adapter|cable|cipher|"
    r"bass\+|bass\s*boost|bass\s*mode|balanced\b|minimal\b|preset|studio\s*eq|eq\s*off|"
    r"pre-?20\d\d|post-?20\d\d|\b20[012]\d\b|\b(1st|2nd|3rd)\s*gen|rev\s*\d|\bv[123]\b|fazor|"
    r"\d+\s*db\b|\b(on|off)-(on|off)\b)",
    re.I,
)

AUTOEQ_MEASURER_RANK = [
    "oratory1990",
    "crinacle",
    "Rtings",
    "Super Review",
    "Innerfidelity",
    "Headphone.com Legacy",
    "Kuulokenurkka",
    "HypetheSonics",
    "Filk",
    "ToneDeafMonk",
    "Jaytiss",
    "Hi End Portable",
    "RikudouGoku",
    "Harpo",
    "Fahryst",
    "kr0mka",
    "Kazi",
    "Regan Cipher",
    "Auriculares Argentina",
    "DHRME",
    "freeryder05",
    "Bakkwatan",
    "Ted's Squig Hoard",
]
MEASURER_IDX = {m.lower(): i for i, m in enumerate(AUTOEQ_MEASURER_RANK)}


def fold_ascii(s: str) -> str:
    for src, dst in [
        ("ä", "ae"),
        ("ö", "oe"),
        ("ü", "ue"),
        ("Ä", "Ae"),
        ("Ö", "Oe"),
        ("Ü", "Ue"),
        ("ß", "ss"),
        ("ø", "o"),
        ("Ø", "o"),
    ]:
        s = s.replace(src, dst)
    s = unicodedata.normalize("NFKD", s)
    return "".join(c for c in s if not unicodedata.combining(c))


def norm_strict(s: str) -> str:
    """Lowercase ASCII-folded alnum, preserving '+' so 'Pro+' never merges with 'Pro'."""
    return re.sub(r"[^a-z0-9+]", "", fold_ascii(s).lower())


def strip_vendor_prefix(vname: str, pname: str) -> str:
    vn_alnum = re.sub(r"[^a-z0-9]", "", fold_ascii(vname).lower())
    m = re.match(r"^\(([^)]+)\)\s+(.+)$", pname)
    if m and re.sub(r"[^a-z0-9]", "", fold_ascii(m.group(1)).lower()) == vn_alnum:
        return m.group(2)
    vt = re.findall(r"[a-z0-9]+", fold_ascii(vname).lower())
    pt = re.findall(r"[a-z0-9]+", fold_ascii(pname).lower())
    if vt and len(pt) > len(vt) and pt[: len(vt)] == vt:
        count = 0
        end_idx = 0
        for mm in re.finditer(r"[A-Za-z0-9]+", fold_ascii(pname)):
            count += 1
            if count == len(vt):
                end_idx = mm.end()
                break
        rest = pname[end_idx:].lstrip(" -:")
        if rest:
            return rest
    return pname


def score_curve(e: dict):
    d = e["data"]
    author = d["author"]
    det = d.get("details", "")
    eid = e["id"]
    n_bands = len(d["parameters"]["bands"])
    has_link = 0 if d.get("link") else 1
    if author == "oratory1990":
        is_qualified = ("•" in det) or ("(" in det) or bool(VARIANT_RE.search(det))
        det_l = det.lower()
        if det_l.startswith("harman target") and "usound" not in det_l:
            tier, sub = 1, 0
        elif det_l.startswith("usound target"):
            tier, sub = 8, 0
        elif det_l.startswith("oratory1990 target"):
            tier, sub = 8, 1
        else:
            tier, sub = 8, 2
    elif author == "AutoEQ":
        is_qualified = ("(" in det) or ("•" in det) or bool(VARIANT_RE.search(det))
        m = re.match(r"^Measured by ([^(\u2022]+)", det)
        meas = m.group(1).strip().lower() if m else ""
        idx = MEASURER_IDX.get(meas, 99)
        if meas == "oratory1990":
            tier, sub = 2, 0
        elif meas == "crinacle":
            tier, sub = 3, 0
        elif meas == "rtings":
            tier, sub = 4, 0
        elif meas == "super review":
            tier, sub = 5, 0
        elif meas == "innerfidelity":
            tier, sub = 6, 0
        else:
            tier, sub = 7, idx
    else:  # Rtings/AutoEQ
        is_qualified = False
        is_5band = (n_bands <= 5) or ("5band" in eid)
        tier = 9
        t_order = {
            "Target_Rtings_com": 0,
            "Target_SoundGuys_Consumer": 1,
            "Target_Harman_IEM": 2,
            "Target_SoundGuys_Studio": 3,
            "Target_SenseLab_Aizu": 4,
            "HRTF_5128_Diffuse_Field": 5,
        }
        t_name = det.split("•")[0].strip()
        sub = (10 if is_5band else 0) + t_order.get(t_name, 9)
    return (1 if is_qualified else 0, tier, sub, has_link, -n_bands, eid)


def encode_varint(n: int) -> bytes:
    assert n >= 0
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            break
    return bytes(out)


def decode_varint(buf: bytes, pos: int):
    val = 0
    shift = 0
    while True:
        b = buf[pos]
        pos += 1
        val |= (b & 0x7F) << shift
        if not (b & 0x80):
            return val, pos
        shift += 7


def zigzag(n: int) -> int:
    return (n << 1) ^ (n >> 31)


def unzigzag(u: int) -> int:
    return (u >> 1) ^ -(u & 1)


def source_digest(models):
    """Hash the selected OPRA records before encoding, in the Rust test's field order."""
    digest = hashlib.sha256(b"FPHQ-all-v1")

    def text(value):
        data = value.encode("utf-8")
        digest.update(struct.pack("<I", len(data)) + data)

    digest.update(struct.pack("<II", len(models), sum(len(m["curves"]) for m in models)))
    kinds = {"peak_dip": 1, "low_shelf": 2, "high_shelf": 3}  # Audio FilterKind
    for model in models:
        text(model["vendor_name"])
        text(model["name"])
        digest.update(struct.pack("<BH", SUBTYPE_CODE[model["subtype"]], len(model["curves"])))
        for curve in model["curves"]:
            text(curve["author"])
            text(curve["details"])
            bands = [b for b in curve["orig_bands"] if b["gain_db"] != 0]
            digest.update(struct.pack("<hB", round(curve["preamp"] * 10), len(bands)))
            for b in sorted(bands, key=lambda b: (b["frequency"], kinds[b["type"]])):
                digest.update(struct.pack(
                    "<BIhH", kinds[b["type"]], round(b["frequency"] * 10),
                    round(b["gain_db"] * 10), round(b["q"] * 100),
                ))
    return digest.hexdigest()


def pack_fphq(models_list, catalog_vendors) -> tuple[bytes, bytes]:
    v_ids = sorted(set(m["vendor_id"] for m in models_list))
    v_idx = {vid: i for i, vid in enumerate(v_ids)}
    v_names = [catalog_vendors[vid] for vid in v_ids]
    authors = sorted(set(c["author"] for m in models_list for c in m["curves"]))
    a_idx = {a: i for i, a in enumerate(authors)}
    det_counts = Counter(c["details"] for m in models_list for c in m["curves"])
    details_list = [s for s, _ in det_counts.most_common()]
    d_idx = {s: i for i, s in enumerate(details_list)}

    def pack_str_table(strings):
        b = bytearray()
        b += encode_varint(len(strings))
        for s in strings:
            enc = s.encode("utf-8")
            b += encode_varint(len(enc)) + enc
        return bytes(b)

    n_curves = sum(len(m["curves"]) for m in models_list)
    n_bands = sum(len(c["bands"]) for m in models_list for c in m["curves"])

    buf = bytearray()
    buf += b"FPHQ"
    buf += struct.pack("<BBHIII", 1, 0, len(v_ids), len(models_list), n_curves, n_bands)
    buf += pack_str_table(v_names)
    buf += pack_str_table(authors)
    buf += pack_str_table(details_list)

    m_vdelta, m_sub_nc, m_names = bytearray(), bytearray(), bytearray()
    prev_v = 0
    for m in models_list:
        vi = v_idx[m["vendor_id"]]
        m_vdelta += encode_varint(vi - prev_v)
        prev_v = vi
        assert len(m["curves"]) <= 0x3F
        m_sub_nc.append((SUBTYPE_CODE[m["subtype"]] << 6) | len(m["curves"]))
        nm_b = m["name"].encode("utf-8")
        m_names += encode_varint(len(nm_b)) + nm_b

    c_meta, c_det, c_preamp = bytearray(), bytearray(), bytearray()
    b_types = bytearray()
    b_freq_lo, b_freq_hi = bytearray(), bytearray()
    b_gain_lo, b_gain_hi = bytearray(), bytearray()
    b_q_lo, b_q_hi = bytearray(), bytearray()
    frac_overrides = []

    type_acc, type_bits, bi = 0, 0, 0
    for m in models_list:
        for c in m["curves"]:
            bands = sorted(c["bands"], key=lambda b: (b["frequency"], TYPE_CODE[b["type"]]))
            assert len(bands) <= 10
            c_meta.append((a_idx[c["author"]] << 4) | len(bands))
            c_det += encode_varint(d_idx[c["details"]])
            c_preamp += encode_varint(zigzag(round(c["preamp"] * 10)))
            for b in bands:
                tc = TYPE_CODE[b["type"]]
                type_acc |= tc << type_bits
                type_bits += 2
                if type_bits == 8:
                    b_types.append(type_acc)
                    type_acc, type_bits = 0, 0
                f10 = round(b["frequency"] * 10)
                f_int, f_frac = divmod(f10, 10)
                if f_frac:
                    frac_overrides.append((bi, f_frac))
                assert 0 <= f_int <= 0xFFFF
                b_freq_lo.append(f_int & 0xFF)
                b_freq_hi.append((f_int >> 8) & 0xFF)
                gz = zigzag(round(b["gain_db"] * 10))
                assert 0 <= gz <= 0xFFFF
                b_gain_lo.append(gz & 0xFF)
                b_gain_hi.append((gz >> 8) & 0xFF)
                q100 = round(b["q"] * 100)
                assert 0 <= q100 <= 0xFFFF
                b_q_lo.append(q100 & 0xFF)
                b_q_hi.append((q100 >> 8) & 0xFF)
                bi += 1
    if type_bits:
        b_types.append(type_acc)

    b_frac = bytearray()
    b_frac += encode_varint(len(frac_overrides))
    prev_bi = 0
    for idx, frac in frac_overrides:
        b_frac += encode_varint(idx - prev_bi)
        b_frac.append(frac)
        prev_bi = idx

    buf += m_vdelta + m_sub_nc + m_names
    buf += c_meta + c_det + c_preamp
    buf += b_types + b_freq_lo + b_freq_hi + b_frac + b_gain_lo + b_gain_hi + b_q_lo + b_q_hi
    raw = bytes(buf)
    candidates = []
    for strat in (zlib.Z_DEFAULT_STRATEGY, zlib.Z_FILTERED):
        co = zlib.compressobj(level=9, method=zlib.DEFLATED, wbits=-15, memLevel=9, strategy=strat)
        candidates.append(co.compress(raw) + co.flush())
    comp = min(candidates, key=len)
    return raw, comp


def unpack_fphq(comp: bytes):
    raw = zlib.decompress(comp, wbits=-15)
    assert raw[:4] == b"FPHQ"
    ver, flags, n_vendors, n_models, n_curves, n_bands = struct.unpack_from("<BBHIII", raw, 4)
    assert ver == 1 and flags == 0
    pos = 4 + struct.calcsize("<BBHIII")

    def unpack_str_table(pos):
        cnt, pos = decode_varint(raw, pos)
        out = []
        for _ in range(cnt):
            ln, pos = decode_varint(raw, pos)
            out.append(raw[pos : pos + ln].decode("utf-8"))
            pos += ln
        return out, pos

    v_names, pos = unpack_str_table(pos)
    authors, pos = unpack_str_table(pos)
    details_list, pos = unpack_str_table(pos)

    m_vidx, cur_v = [], 0
    for _ in range(n_models):
        d, pos = decode_varint(raw, pos)
        cur_v += d
        m_vidx.append(cur_v)

    m_sub_nc = raw[pos : pos + n_models]
    pos += n_models
    m_names = []
    for _ in range(n_models):
        ln, pos = decode_varint(raw, pos)
        m_names.append(raw[pos : pos + ln].decode("utf-8"))
        pos += ln

    c_meta = raw[pos : pos + n_curves]
    pos += n_curves
    c_det = []
    for _ in range(n_curves):
        di, pos = decode_varint(raw, pos)
        c_det.append(details_list[di])
    c_preamp = []
    for _ in range(n_curves):
        zz, pos = decode_varint(raw, pos)
        c_preamp.append(unzigzag(zz) / 10.0)

    n_type_bytes = (n_bands + 3) // 4
    b_types = raw[pos : pos + n_type_bytes]
    pos += n_type_bytes

    f_lo = raw[pos : pos + n_bands]
    pos += n_bands
    f_hi = raw[pos : pos + n_bands]
    pos += n_bands
    b_freqs_int = [f_lo[i] | (f_hi[i] << 8) for i in range(n_bands)]

    n_frac, pos = decode_varint(raw, pos)
    frac_map, cur_bi = {}, 0
    for _ in range(n_frac):
        dbi, pos = decode_varint(raw, pos)
        cur_bi += dbi
        frac_map[cur_bi] = raw[pos]
        pos += 1

    g_lo = raw[pos : pos + n_bands]
    pos += n_bands
    g_hi = raw[pos : pos + n_bands]
    pos += n_bands
    b_gains = [unzigzag(g_lo[i] | (g_hi[i] << 8)) / 10.0 for i in range(n_bands)]

    q_lo = raw[pos : pos + n_bands]
    pos += n_bands
    q_hi = raw[pos : pos + n_bands]
    pos += n_bands
    b_qs = [(q_lo[i] | (q_hi[i] << 8)) / 100.0 for i in range(n_bands)]

    assert pos == len(raw)

    models_out, ci, bi = [], 0, 0
    for mi in range(n_models):
        vi = m_vidx[mi]
        sub = m_sub_nc[mi] >> 6
        nc = m_sub_nc[mi] & 0x3F
        curves_out = []
        for _ in range(nc):
            ai = c_meta[ci] >> 4
            nb = c_meta[ci] & 0x0F
            bands_out = []
            for _ in range(nb):
                tc = (b_types[bi >> 2] >> ((bi & 3) * 2)) & 3
                bands_out.append(
                    {
                        "type": CODE_TYPE[tc],
                        "frequency": b_freqs_int[bi] + frac_map.get(bi, 0) / 10.0,
                        "gain_db": b_gains[bi],
                        "q": b_qs[bi],
                    }
                )
                bi += 1
            curves_out.append(
                {
                    "author": authors[ai],
                    "details": c_det[ci],
                    "preamp": c_preamp[ci],
                    "bands": bands_out,
                }
            )
            ci += 1
        models_out.append(
            {
                "vendor_name": v_names[vi],
                "name": m_names[mi],
                "subtype": sub,
                "curves": curves_out,
            }
        )
    return models_out


def biquad_coeffs(btype, rate, f0, q, gain_db):
    w0 = 2.0 * math.pi * f0 / rate
    sw, cw = math.sin(w0), math.cos(w0)
    a = 10.0 ** (gain_db / 40.0)
    alpha = sw / (2.0 * q)
    if btype == "peak_dip":
        b0, b1, b2 = 1.0 + alpha * a, -2.0 * cw, 1.0 - alpha * a
        a0, a1, a2 = 1.0 + alpha / a, -2.0 * cw, 1.0 - alpha / a
    elif btype == "low_shelf":
        k = 2.0 * math.sqrt(a) * alpha
        b0 = a * ((a + 1.0) - (a - 1.0) * cw + k)
        b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cw)
        b2 = a * ((a + 1.0) - (a - 1.0) * cw - k)
        a0 = (a + 1.0) + (a - 1.0) * cw + k
        a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cw)
        a2 = (a + 1.0) + (a - 1.0) * cw - k
    elif btype == "high_shelf":
        k = 2.0 * math.sqrt(a) * alpha
        b0 = a * ((a + 1.0) + (a - 1.0) * cw + k)
        b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cw)
        b2 = a * ((a + 1.0) + (a - 1.0) * cw - k)
        a0 = (a + 1.0) - (a - 1.0) * cw + k
        a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cw)
        a2 = (a + 1.0) - (a - 1.0) * cw - k
    else:
        raise ValueError(f"unsupported filter type: {btype}")
    return (b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0)


def verify_roundtrip(models, comp: bytes):
    unpacked = unpack_fphq(comp)
    assert len(unpacked) == len(models)

    persist_keys = set()
    n_curves = 0
    for mo, mu in zip(models, unpacked):
        assert mo["vendor_name"] == mu["vendor_name"] and mo["name"] == mu["name"]
        assert len(mo["curves"]) == len(mu["curves"])
        for co, cu in zip(mo["curves"], mu["curves"]):
            assert co["author"] == cu["author"] and co["details"] == cu["details"]
            pk = (
                mu["vendor_name"],
                mu["name"],
                cu["author"],
                cu["details"],
                len(cu["bands"]),
                round(cu["preamp"] * 10),
                tuple(
                    (b["type"], round(b["frequency"] * 10), round(b["gain_db"] * 10), round(b["q"] * 100))
                    for b in cu["bands"]
                ),
            )
            assert pk not in persist_keys, f"Duplicate persist key: {pk}"
            persist_keys.add(pk)
            n_curves += 1

    max_err = {}
    try:
        import numpy as np

        freqs = np.geomspace(20.0, 20000.0, 500)
        trigs = {
            r: (
                np.cos(2 * np.pi * freqs / r),
                -np.sin(2 * np.pi * freqs / r),
                np.cos(4 * np.pi * freqs / r),
                -np.sin(4 * np.pi * freqs / r),
            )
            for r in (44100, 48000, 96000)
        }

        def eval_resp(bands, preamp, rate):
            c1, s1, c2, s2 = trigs[rate]
            ms = np.ones_like(c1)
            for b in bands:
                b0, b1, b2, a1, a2 = biquad_coeffs(b["type"], rate, b["frequency"], b["q"], b["gain_db"])
                nr, ni = b0 + b1 * c1 + b2 * c2, b1 * s1 + b2 * s2
                dr, di = 1.0 + a1 * c1 + a2 * c2, a1 * s1 + a2 * s2
                ms *= (nr * nr + ni * ni) / (dr * dr + di * di)
            return preamp + 10.0 * np.log10(np.maximum(ms, 1e-30))

        max_err = {44100: 0.0, 48000: 0.0, 96000: 0.0}
        for mo, mu in zip(models, unpacked):
            for co, cu in zip(mo["curves"], mu["curves"]):
                for rate in (44100, 48000, 96000):
                    err = float(
                        np.max(
                            np.abs(
                                eval_resp(co["orig_bands"], co["preamp"], rate)
                                - eval_resp(cu["bands"], cu["preamp"], rate)
                            )
                        )
                    )
                    if err > max_err[rate]:
                        max_err[rate] = err
        assert all(e <= 0.01 for e in max_err.values()), f"Round-trip error too large: {max_err}"
    except ImportError:
        max_err = None
    return n_curves, max_err


def main():
    parser = argparse.ArgumentParser(description="Pack OPRA database_v1.jsonl into FPHQ v1.")
    parser.add_argument("input", type=Path, help="Path to OPRA dist/database_v1.jsonl")
    parser.add_argument(
        "output",
        type=Path,
        nargs="?",
        default=Path(__file__).resolve().parent / "headphones_v1.fphq.deflate",
        help="Output path for packed .fphq.deflate file",
    )
    args = parser.parse_args()

    vendors, products, eqs = {}, {}, []
    raw_jsonl_bytes = args.input.read_bytes()
    for line in raw_jsonl_bytes.decode("utf-8").splitlines():
        if not line.strip():
            continue
        obj = json.loads(line)
        t = obj["type"]
        if t == "vendor":
            vendors[obj["id"]] = obj["data"]
        elif t == "product":
            products[obj["id"]] = obj["data"]
        elif t == "eq":
            eqs.append(obj)

    prod_eqs = defaultdict(list)
    for e in eqs:
        prod_eqs[e["data"]["product_id"]].append(e)

    # 1. Exact folded vendor merge.
    v_by_norm = defaultdict(list)
    for vid, v in vendors.items():
        v_by_norm[re.sub(r"[^a-z0-9]", "", fold_ascii(v["name"]).lower())].append(vid)
    v_auto_map = {}
    for vids in v_by_norm.values():
        if len(vids) > 1:
            canon = max(vids, key=lambda vid: sum(1 for p in products.values() if p["vendor_id"] == vid))
            for vid in vids:
                v_auto_map[vid] = canon

    # 2. Safe product grouping (strip redundant leading vendor prefix; keep '+' strict).
    groups = defaultdict(list)
    empty_dropped = 0
    test_dropped = 0
    for pid, p in products.items():
        if pid in ("unknown::test_1", "unknown::test_2"):
            test_dropped += 1
            continue
        if len(prod_eqs[pid]) == 0:
            empty_dropped += 1
            continue
        cv = v_auto_map.get(p["vendor_id"], p["vendor_id"])
        vname = vendors[cv]["name"]
        stripped = strip_vendor_prefix(vname, p["name"])
        groups[(cv, norm_strict(stripped))].append(pid)

    catalog_vendors = {}
    models = []
    unsupported_curves = 0
    exact_dup_curves = 0
    unlinked_label_dups = 0
    zero_gain_bands_stripped = 0
    merged_product_dups = 0

    for (cv, _), pids in sorted(groups.items()):
        vname = vendors[cv]["name"]
        catalog_vendors[cv] = vname
        merged_product_dups += len(pids) - 1

        all_eqs = [e for pid in pids for e in prod_eqs[pid]]
        valid = []
        for e in all_eqs:
            bands = e["data"]["parameters"]["bands"]
            if len(bands) <= 10 and all(b["type"] in ALLOWED_TYPES for b in bands):
                valid.append(e)
            else:
                unsupported_curves += 1
        if not valid:
            continue
        valid.sort(key=score_curve)

        # Deduplicate exact-parameter curves within the merged model.
        dedup = []
        seen = set()
        for e in valid:
            p = e["data"]["parameters"]
            nz_bands = [b for b in p["bands"] if b["gain_db"] != 0]
            sig = (p["gain_db"], tuple((b["type"], b["frequency"], b["gain_db"], b["q"]) for b in nz_bands))
            if sig not in seen:
                seen.add(sig)
                dedup.append((e, nz_bands))
            else:
                exact_dup_curves += 1

        # When a model has multiple curves with the same (author, details) label and at
        # least one carries an OPRA source link, drop the unlinked older revision(s).
        linked_labels = {
            (e["data"]["author"], e["data"]["details"])
            for e, _ in dedup
            if e["data"].get("link")
        }
        kept = []
        for e, nz_bands in dedup:
            lbl = (e["data"]["author"], e["data"]["details"])
            if lbl in linked_labels and not e["data"].get("link"):
                unlinked_label_dups += 1
                continue
            zero_gain_bands_stripped += len(e["data"]["parameters"]["bands"]) - len(nz_bands)
            kept.append((e, nz_bands))

        def prod_rank(pid):
            vcnt = sum(
                1
                for e in prod_eqs[pid]
                if len(e["data"]["parameters"]["bands"]) <= 10
                and all(b["type"] in ALLOWED_TYPES for b in e["data"]["parameters"]["bands"])
            )
            nm = strip_vendor_prefix(vname, products[pid]["name"])
            return (vcnt, 1 if nm == products[pid]["name"] else 0, 1 if " " in nm else 0, -len(nm), pid)

        canon_pid = max(pids, key=prod_rank)
        models.append(
            {
                "vendor_id": cv,
                "vendor_name": vname,
                "name": strip_vendor_prefix(vname, products[canon_pid]["name"]),
                "subtype": products[canon_pid]["subtype"],
                "curves": [
                    {
                        "author": e["data"]["author"],
                        "details": e["data"]["details"],
                        "preamp": e["data"]["parameters"]["gain_db"],
                        "bands": nz_bands,
                        "orig_bands": e["data"]["parameters"]["bands"],
                    }
                    for e, nz_bands in kept
                ],
            }
        )

    source_sha256 = source_digest(models)
    raw, comp = pack_fphq(models, catalog_vendors)
    n_curves, max_err = verify_roundtrip(models, comp)
    args.output.write_bytes(comp)

    stats = {
        "opra_repo": OPRA_REPO,
        "opra_commit": OPRA_COMMIT,
        "input_sha256": hashlib.sha256(raw_jsonl_bytes).hexdigest(),
        "source_sha256": source_sha256,
        "output_sha256": hashlib.sha256(comp).hexdigest(),
        "vendors_in": len(vendors),
        "vendors_out": len(catalog_vendors),
        "products_in": len(products),
        "empty_products_dropped": empty_dropped,
        "test_products_dropped": test_dropped,
        "merged_product_dups": merged_product_dups,
        "models_out": len(models),
        "curves_in": len(eqs),
        "unsupported_curves_dropped": unsupported_curves,
        "exact_dup_curves_dropped": exact_dup_curves,
        "unlinked_same_label_curves_dropped": unlinked_label_dups,
        "curves_out": n_curves,
        "zero_gain_bands_stripped": zero_gain_bands_stripped,
        "bands_out": sum(len(c["bands"]) for m in models for c in m["curves"]),
        "uncompressed_bin_bytes": len(raw),
        "deflate_bytes": len(comp),
        "max_roundtrip_err_db": max_err,
    }
    print(json.dumps(stats, indent=2))


if __name__ == "__main__":
    main()
