// What a phone's sheet holds, made as it's asked for ([data-detail]) from what the page already
// says: the table of measurements, the two folders, the song's lines, the desktop files.
import { lineItems, lineKeys, markLines } from "../../demo/lyric-lines";
import { formatTime, lineNow, type Player } from "../../demo/player";
import { closeSheet, openSheet } from "./sheet";

const $ = <T extends Element = HTMLElement>(selector: string, from: ParentNode = document) => from.querySelector<T>(selector)!;
const $$ = <T extends Element = HTMLElement>(selector: string, from: ParentNode = document) => [...from.querySelectorAll<T>(selector)];
/** What it says, on one line. */
const said = (el: Element) => el.textContent!.trim().replace(/\s+/g, " ");

function make<K extends keyof HTMLElementTagNameMap>(tag: K, ...content: (Node | string)[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  el.append(...content);
  return el;
}
/** A name and its figure, each on its own line of a list. */
const pair = (name: string, value: string) => [make("dt", name), make("dd", value)];

function measures(): Node[] {
  const apps = $$("#figures thead .who").map(said);
  const versions = $$("#figures thead .ver").map(said);
  const rows = $$("#figures tbody tr").map((row) => {
    // (A finger chooses and presses: the table's words are for a desk.)
    const name = said($(".m", row)).replace("Click to", "Play to");
    const note = said($(".n", row)).replace("clicking a song’s play button", "choosing Play on a song").replace(" clicks", " presses");
    const values = $$("td", row).map((cell, i) => pair(apps[i], $(".fig", cell) ? said($(".fig", cell)) : "Not measured"));
    const list = make("dl", ...values.flat());
    list.className = "apps";
    return make("section", make("h3", name), make("p", note), list);
  });
  const how = make("p", `${said($("[data-measured]"))} `, $(".method a").cloneNode(true));
  return [...rows, make("p", apps.map((app, i) => `${app} ${versions[i]}`).join(" · ")), how];
}

function folders(): Node[] {
  const leaves = $("#leaves");
  const files = (list: Element[]) => make("dl", ...list.flatMap((li) => pair(said($(".fname", li)), said($(".fsize", li)))));
  const pear = $(".pear", leaves);
  const parts = $$("[data-note-for]", leaves).map((card) =>
    make("section", make("h3", `${said($(".note-name", card))} · ${said($(".num", card))}`), files($$(`li[data-group="${card.dataset.noteFor}"]`, pear))),
  );
  const rest = make("section", files($$("li:not([data-group])", pear)));
  const installed = $$("[data-scale]", leaves).flatMap((row) => pair(said($(".who", row)), said($(".fig", row))));
  return [
    make("p", `Pear Desktop 3.12 · ${said($(".status", pear))}`),
    make("p", said($(".source-line", leaves))),
    ...parts,
    rest,
    make("h3", "Installed on Windows"),
    make("dl", ...installed),
    make("p", "The installer adds licence notices and an uninstaller."),
  ];
}

/** Every line of the song, the one being sung marked. One pressed plays from there. (The song's own:
 *  the card on the page waits with a new song's while it's off the screen.) */
function lines(player: Player, from: HTMLElement): HTMLElement {
  const list = make("div");
  list.setAttribute("role", "toolbar");
  list.setAttribute("aria-orientation", "vertical");
  list.ariaLabel = "Play from a line";
  lineKeys(list);
  for (const li of lineItems(player.state.song!, "cue")) {
    const cue = li.firstElementChild as HTMLButtonElement;
    const at = Number(cue.dataset.at);
    cue.ariaLabel = `Play from ${formatTime(at)}, ${said(cue)}`;
    cue.append(make("span", formatTime(at)), make("span", ...cue.childNodes));
    cue.addEventListener("click", () => {
      closeSheet();
      from.focus({ preventScroll: true });
      player.seek(at);
      if (!player.state.playing) player.resume();
    });
    list.append(cue);
  }
  return list;
}

export function bindDetails(player: Player): void {
  let shown: { song: string; list: HTMLElement; from: HTMLElement; line: number } | undefined;
  const open: Record<string, (from: HTMLElement) => void> = {
    measures: (from) => openSheet(from, "All measurements", ...measures()),
    folders: (from) => openSheet(from, "What’s in the folders", ...folders()),
    files: (from) => openSheet(from, "Desktop files", $<HTMLTemplateElement>("[data-files]").content.cloneNode(true)),
    lyrics(from) {
      const { id, title, lyrics } = player.state.song!;
      const list = lyrics.length ? lines(player, from) : make("p", "No lyrics for this song.");
      const line = lineNow(player.state);
      markLines(list, line);
      openSheet(from, title, list);
      shown = { song: id, list, from, line };
      const sung = list.querySelector<HTMLElement>("[aria-current]");
      if (sung) list.parentElement!.scrollTo(0, sung.offsetTop - 180);
    },
  };
  // The next song's, once it plays.
  player.subscribe((s) => {
    // (Nor while its sheet is on its way out.)
    if (!shown?.list.isConnected || shown.list.closest("[data-closing]") || !s.song) return;
    if (s.song.id !== shown.song) return open.lyrics(shown.from);
    const line = lineNow(s);
    if (line !== shown.line) {
      shown.line = line;
      markLines(shown.list, line);
    }
  });
  for (const b of $$("[data-detail]")) b.addEventListener("click", () => open[b.dataset.detail!](b));
  const phone = matchMedia("(width < 761px)");
  $("[data-all-rows]").addEventListener("click", (e) => phone.matches && open.measures(e.currentTarget as HTMLElement));
  // The header's menu has the files too.
  $('#fly-secs [href="#download"]').addEventListener("click", (e) => {
    if (!phone.matches) return;
    e.preventDefault();
    $("#fly-secs").hidePopover();
    open.files($("[data-secs]"));
  });
}
