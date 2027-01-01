// Binds every `[data-replica]` on the page to the one shared player store, and the desktop
// around it (the taskbar button, the tray icon and its hover text) to the same state.

import { songs, type Song } from "../scripts/page-songs";
import {
  albumLine,
  createPlayer,
  formatTime,
  isNowView,
  readingLine,
  lyricsSource,
  moving,
  songsLeft,
  type Player,
  type PlayerState,
  type QueueTab,
  type View,
} from "./player";
import { setGlow } from "./glow";
import { runLine } from "./lines";
import { followLyrics } from "./follow";
import { bindAudio } from "./audio";
import { lineItems, markLines } from "./lyric-lines";

let shared: Player | null = null;

// The toast: one timer for the page (every player shows the same toast; resting the pointer
// on any of them holds it), and one live region that's always there, so it's announced
// once (a region that appears with its text often isn't read at all).
let toastTimer = 0;
let toastHeld = false;
function armToast(player: Player) {
  clearTimeout(toastTimer);
  if (!toastHeld) toastTimer = window.setTimeout(() => player.dismissToast(), 5000);
}
function holdToast(held: boolean, player: Player) {
  toastHeld = held;
  if (held) clearTimeout(toastTimer);
  else armToast(player);
}

const $ = <T extends Element = HTMLElement>(root: ParentNode, sel: string) => root.querySelector<T>(sel);
const $$ = <T extends Element = HTMLElement>(root: ParentNode, sel: string) => [...root.querySelectorAll<T>(sel)];

function setAll(root: ParentNode, sel: string, fn: (el: HTMLElement) => void) {
  for (const el of $$(root, sel)) fn(el);
}

const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The song's lines, and under them where they come from (as the app's lyrics view ends). */
function linesWithSource(song: Song): HTMLLIElement[] {
  const items = lineItems(song, "line");
  if (!items.length) return [];
  const source = document.createElement("li");
  source.className = "source";
  source.textContent = lyricsSource(song);
  return [...items, source];
}

/** A song row as the app's SongRow draws it, cloned from the Up next list's own markup. */
function songRow(template: HTMLElement, song: Song, current: boolean): HTMLElement {
  const row = template.cloneNode(true) as HTMLElement;
  row.dataset.play = song.id;
  row.dataset.row = song.id;
  row.ariaCurrent = current ? "true" : null;
  const img = row.querySelector("img")!;
  img.src = song.cover;
  img.loading = "eager";
  $(row, ".t")!.textContent = song.title;
  $(row, ".a")!.textContent = song.artist;
  $(row, ".dur")!.textContent = formatTime(song.durationMs);
  $(row, ".row-album")!.textContent = song.album?.title ?? "";
  return row;
}

function bindReplica(root: HTMLElement, player: Player) {
  // Inert until now (Replica.astro): without script it is a still of the app, not a hundred
  // controls that do nothing.
  root.inert = false;
  // On the page's desktop (Window.astro) the caption buttons act on the window: minimise to
  // the tray, maximise and restore, close (which asks, as the app does). Elsewhere the three are
  // only drawn: the title bar's window buttons, with nothing to press.
  const inWindow = !!root.closest("[data-window]");
  if (!inWindow) {
    for (const el of $$<HTMLButtonElement>(root, ".caption button")) {
      el.disabled = true;
      el.setAttribute("aria-hidden", "true");
      el.tabIndex = -1;
    }
  }
  const windowAct = (act: string) => root.dispatchEvent(new CustomEvent("fp-window", { bubbles: true, detail: act }));
  // The compact sheet belongs to this window. Opening it leaves the wide panel choices
  // alone, including those of the other windows sharing the player.
  // (Its width as the styles see it, unrounded: half of an odd screen is 951.5 px.)
  const under = (limit: number) => {
    const w = parseFloat(getComputedStyle(root).width);
    return w > 0 && w < limit;
  };
  const narrow = () => under(952);
  let compact = narrow();
  const queuePanel = $(root, "[data-queue]")!;
  const queueButton = $(root, ".queue-btn")!;
  const focusQueueTab = () => $(queuePanel, '[aria-selected="true"]')?.focus({ preventScroll: true });
  let sheetOpener: HTMLElement | null = null;
  // Only the content under the sheet is covered. The header and transport stay usable.
  const coverPage = (on: boolean) => setAll(root, ".sidebar, .page, .np, .lyrics", (el) => (el.inert = on));
  const setSheet = (opener: HTMLElement | null) => {
    sheetOpener = opener;
    last.queueOpen = undefined;
    render(player.state);
    if (opener) focusQueueTab();
  };
  // The sidebar's toggle (sidebar_toggle.slint) folds the sidebar to its icon rail and back, the
  // page gliding with its edge while data-side-slide is set (replica.css); at once with reduced
  // motion. Where the app folds it to leave space for the page (shell/sidebar.rs),
  // the toggle opens a drawer instead. Up next needs 400 px beside a 568 px page.
  const forcedRail = () => under(player.state.queueOpen ? 1200 : 1040);
  let slideEnd = 0;
  const slide = () => {
    clearTimeout(slideEnd);
    if (reduced()) delete root.dataset.sideSlide;
    else {
      root.dataset.sideSlide = "";
      slideEnd = window.setTimeout(() => delete root.dataset.sideSlide, 320);
    }
  };
  const labelToggle = () => {
    const forced = forcedRail();
    root.toggleAttribute("data-forced", forced);
    if (!forced) delete root.dataset.sideOver;
    const folded = forced ? root.dataset.sideOver !== "true" : root.dataset.rail === "true";
    setAll(root, '[data-act="sidebar"]', (el) => el.setAttribute("aria-label", folded ? "Expand sidebar" : "Collapse sidebar"));
  };
  const toggleSidebar = () => {
    slide();
    if (forcedRail()) root.dataset.sideOver = String(root.dataset.sideOver !== "true");
    else root.dataset.rail = String(root.dataset.rail !== "true");
    labelToggle();
  };
  const closeOver = () => {
    if (root.dataset.sideOver !== "true") return;
    slide();
    delete root.dataset.sideOver;
    labelToggle();
  };
  const resized = () => {
    labelToggle();
    if (narrow() !== compact) {
      compact = !compact;
      setSheet(null);
    }
  };
  new ResizeObserver(resized).observe(root);
  // The story measures the app in the frame it resizes it, before the observer answers.
  root.addEventListener("fp-resized", resized);
  const lines = $<HTMLOListElement>(root, "[data-lines]")!;
  // The side panel's Lyrics tab: the same lines on a card, following the song on their own.
  const sideLines = $<HTMLOListElement>(root, "[data-side-lines]")!;
  const sidePanel = $(root, "[data-side-lyrics]")!;
  const seek = $<HTMLInputElement>(root, "[data-seek]")!;
  const seekLine = $(root, "[data-seek-line]")!;
  const seekTip = $(root, "[data-seek-tip]")!;
  const thumb = $(root, "[data-thumb]")!;
  // Out of view (the stage scrolled away, Make it yours not reached yet), nothing in it runs:
  // its progress lines wait in place and its playing mark holds still (app-controls.css),
  // starting from where the song is when it comes back. Off screen, the browser may tick
  // them on the page's own thread.
  const io = new IntersectionObserver(
    (es) => {
      // The latest answer (a busy moment can deliver two in one call).
      const e = es[es.length - 1];
      if (e.isIntersecting === !root.hasAttribute("data-away")) return;
      root.toggleAttribute("data-away", !e.isIntersecting);
      last.run = "";
      // Back in view: its lines are marked and placed again where the song is.
      if (e.isIntersecting) {
        last.line = undefined;
        instant = true;
      }
      render(player.state);
    },
    { rootMargin: "64px" },
  );
  io.observe(root);
  // Its section waited to be laid out (src/scripts/release.ts): asked again once it is.
  const ask = () => {
    io.unobserve(root);
    io.observe(root);
  };
  document.addEventListener("released", (e) => (e as CustomEvent<Element>).detail.contains(root) && ask());
  root.closest("main > section")?.addEventListener("contentvisibilityautostatechange", (e) => !(e as Event & { skipped: boolean }).skipped && ask());
  for (const type of ["pointerenter", "pointerleave", "focusin", "focusout"])
    seekLine.addEventListener(type, () => {
      last.run = "";
      render(player.state);
    });
  const track = thumb.parentElement!;
  let lineW = -1;
  new ResizeObserver(([e]) => {
    const w = Math.round(e.contentRect.width);
    if (lineW >= 0 && w !== lineW) {
      last.run = "";
      render(player.state);
    }
    lineW = w;
  }).observe(track);
  const searchInput = $<HTMLInputElement>(root, "[data-search-input]")!;
  const hint = searchInput.placeholder;
  // The sidebar and Up next can both resize the field without resizing the window.
  new ResizeObserver(([entry]) => {
    searchInput.placeholder = entry.contentRect.width >= 248 ? hint : "Search";
  }).observe(searchInput);
  // Fit whole covers below 1200 px (ui/size.rs, fit_covers). Add a column
  // before the spare space would stretch a cover by more than 24 px.
  const fits: (() => void)[] = [];
  setAll(root, ".song-shelf", (rail) => {
    const head = rail.previousElementSibling!;
    const [left, right] = $$<HTMLButtonElement>(head, "button");
    const stride = rail.closest(".home") ? 188 : 212; // cover plus the 20 px gap
    let turn = 0;
    const update = () => {
      const focused = document.activeElement;
      left.disabled = rail.scrollLeft < 1;
      right.disabled = rail.scrollWidth - rail.clientWidth - rail.scrollLeft < 1;
      if (focused === right && right.disabled) left.focus({ preventScroll: true });
      if (focused === left && left.disabled) right.focus({ preventScroll: true });
    };
    rail.addEventListener("scroll", update);
    const fit = () => {
      const width = parseFloat(getComputedStyle(head).width);
      if (!(width > 0)) return; // hidden
      const span = width + 20;
      const count = under(1200) ? Math.max(Math.round(span / stride), Math.ceil(span / (stride + 24))) : 0;
      rail.style.setProperty("--step", `${count ? span / count : stride}px`);
      turn = count ? span : Math.floor(span / stride) * stride;
      update();
    };
    fits.push(fit);
    new ResizeObserver(fit).observe(head);
    left.onclick = () => rail.scrollBy(-turn, 0);
    right.onclick = () => rail.scrollBy(turn, 0);
  });
  const volume = $<HTMLInputElement>(root, "[data-volume]")!;
  const volumeWrap = $(root, "[data-volume-wrap]")!;
  const rowTemplate = $(root, ".queue [data-row]")!;
  const toast = $(root, "[data-toast]")!;
  const toastText = $(root, "[data-toast-text]")!;
  // Both parts travel together even when the small layout puts them side by side.
  const sleeve = $$(root, ".np-cover, .np-text");
  const box = (el: HTMLElement) => el.getBoundingClientRect();
  let turn: (() => number[] | undefined) | undefined;
  const menus = $$<HTMLDetailsElement>(root, ".more, .languages");
  const speed = $<HTMLInputElement>(root, ".speed [type=range]")!;
  const pitch = $<HTMLInputElement>(root, ".speed [type=checkbox]")!;
  const rates = $$<HTMLButtonElement>(root, ".rates button");
  speed.oninput = pitch.onchange = () => player.setSpeed(speed.valueAsNumber, pitch.checked);
  speed.ondblclick = () => player.setSpeed(1, pitch.checked);
  speed.onkeydown = (e) => {
    if (e.key !== "PageUp" && e.key !== "PageDown") return;
    e.preventDefault();
    speed.stepUp(e.key === "PageUp" ? 5 : -5);
    player.setSpeed(speed.valueAsNumber, pitch.checked);
  };
  for (const b of rates) {
    b.onclick = () => player.setSpeed(+b.value, pitch.checked);
    b.onkeydown = (e) => {
      if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
        e.preventDefault();
        rates[rates.indexOf(b) + (e.key === "ArrowLeft" ? -1 : 1)]?.focus();
      }
    };
  }
  for (const box of $$<HTMLInputElement>(root, ".languages input")) {
    box.checked = !!$(document, ".languages :checked");
    box.onchange = () => {
      for (const other of $$<HTMLInputElement>(document, ".languages input")) other.checked = box.checked;
    };
  }

  let last: {
    view?: View;
    song?: string | null;
    playing?: boolean;
    second?: number;
    line?: number;
    minimised?: boolean;
    lyricsOn?: boolean;
    theme?: string;
    query?: string;
    result?: string | null;
    liked?: boolean;
    shuffle?: boolean;
    repeat?: string;
    speed?: number;
    volume?: number;
    muted?: boolean;
    queueOpen?: boolean;
    sideOpen?: boolean;
    tabs?: string;
    queue?: string;
    sideShown?: boolean;
    sideOnNow?: boolean;
    sideLine?: number;
    sideSong?: string;
    history?: string;
    likedList?: string;
    toast?: number | null;
    run?: string;
    transport?: string;
  } = {};

  // The lines follow the song; the wheel or a finger over them moves them for a while.
  const lyricsPanel = $(root, "[data-lyrics]")!;
  const follower = followLyrics(lyricsPanel, lines);
  const sideFollower = followLyrics(sidePanel, sideLines);
  // The window resized (the page's desktop lays the app out for its size): the lines wrap
  // anew, so the one being sung is placed again at once, as the app's do.
  {
    let seen = "";
    new ResizeObserver(() => {
      const size = `${lyricsPanel.clientWidth}x${lyricsPanel.clientHeight}`;
      if (!lyricsPanel.clientWidth || size === seen) return;
      seen = size;
      follower.follow(readingLine(player.state), true);
      last.sideShown = false;
    }).observe(lyricsPanel);
  }
  // The lyrics' own boxes (the stage's, the side panel's): with the window in view but its
  // lyrics not (only its foot on screen, under the bar, while the next section is read), the
  // lines wait too, and are marked again where the song is as one comes back. A box with no
  // layout (lyrics off, another page shown) holds nothing back: its lines stay current for
  // when it shows.
  let lyricsAway = false;
  {
    const seen = new Set<Element>();
    const off = new Set<Element>();
    const io = new IntersectionObserver((es) => {
      for (const e of es) {
        seen.delete(e.target);
        off.delete(e.target);
        if (e.isIntersecting) seen.add(e.target);
        else if (e.boundingClientRect.height > 0) off.add(e.target);
      }
      const away = !seen.size && off.size > 0;
      if (away === lyricsAway) return;
      lyricsAway = away;
      if (away) return;
      last.line = undefined;
      instant = true;
      render(player.state);
    });
    const watch = () => [lyricsPanel, sidePanel].forEach((b) => (io.unobserve(b), io.observe(b)));
    watch();
    // Asked again once its section is laid out (above): until then they have no box.
    document.addEventListener("released", (e) => (e as CustomEvent<Element>).detail.contains(root) && watch());
  }

  // --- What the visitor does ---------------------------------------------------------
  // Escape returns to the opener. A press or the keys moving outside dismisses either menu.
  // (Not by the focus: a press on a button moves that to what is round it in WebKit.)
  // Firefox leaves what gets the keys as it is while some of it shows.
  root.addEventListener("focusin", ({ target }) => {
    const el = target as Element;
    if (el.matches(".page :focus-visible")) el.scrollIntoView({ block: "nearest" });
  });
  const closeMenu = (menu: HTMLDetailsElement) => {
    menu.open = false;
    $(menu, "summary")!.focus();
  };
  for (const type of ["pointerdown", "keyup", "keydown"])
    document.addEventListener(
      type,
      (e) => {
        const menu = menus.find((m) => m.open);
        if (!menu) return;
        if ((e as KeyboardEvent).key === "Escape") {
          e.preventDefault();
          closeMenu(menu);
        } else if (type !== "keydown" && !menu.contains(e.target as Node)) menu.open = false;
      },
      true,
    );
  root.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.isComposing || e.metaKey || e.altKey || e.shiftKey) return;
    if (e.ctrlKey) {
      if (e.key.toLowerCase() === "k") {
        e.preventDefault();
        closeOver();
        if (sheetOpener) setSheet(null);
        if (isNowView(player.state.view)) player.back();
        searchInput.focus();
      }
      return;
    }
    if (e.key === "Escape" && sheetOpener) {
      e.preventDefault();
      const opener = sheetOpener;
      setSheet(null);
      (opener.offsetWidth ? opener : queueButton).focus();
      return;
    }
    const tab = (e.target as HTMLElement).closest<HTMLElement>('[role="tab"]');
    if (!tab) return;
    const tabs = $$(tab.parentElement!, '[role="tab"]:not([hidden])');
    const i = tabs.indexOf(tab);
    const to = ({ Home: 0, End: -1, ArrowLeft: i - 1, ArrowRight: (i + 1) % tabs.length } as Record<string, number>)[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const next = tabs.at(to)!;
    next.focus();
    next.click();
  });

  root.addEventListener("click", (e) => {
    const target = (e.target as Element).closest<HTMLElement>("[data-play], [data-act], [data-page], [data-tab], [data-chip], .line");
    if (!(e.target as Element).closest('.sidebar, [data-act="sidebar"]')) closeOver();
    if (!target || !root.contains(target)) return;
    const menu = target.closest("details");
    if (menu) closeMenu(menu);
    // A click on a control with a tooltip hides the tooltip until the pointer leaves.
    const tipped = target.closest<HTMLElement>(".fp-tipped");
    // One listener however often it is pressed (a key repeats and never leaves).
    if (tipped && !tipped.hasAttribute("data-dismissed")) {
      tipped.dataset.dismissed = "";
      tipped.addEventListener("pointerleave", () => delete tipped.dataset.dismissed, { once: true });
    }
    if (target.matches(".line")) {
      follower.release();
      sideFollower.release();
      player.seek(Number(target.dataset.at));
      // Keyboard activation plays from here. A pointer can still seek while paused.
      if (!e.detail && target.matches(":focus-visible") && !player.state.playing) player.resume();
      return;
    }
    if (target.dataset.page) {
      closeOver();
      player.show(target.dataset.page as View);
      return;
    }
    if (target.dataset.tab) {
      player.setQueueTab(target.dataset.tab as QueueTab);
      return;
    }
    if (target.dataset.chip) {
      const i = target.dataset.chip;
      setAll(root, "[data-chip]", (c) => {
        c.setAttribute("aria-selected", String(c.dataset.chip === i));
        c.tabIndex = c.dataset.chip === i ? 0 : -1;
      });
      setAll(root, "[data-chip-list]", (l) => (l.hidden = l.dataset.chipList !== i));
      return;
    }
    if (target.dataset.play) {
      // The current song's row toggles it, as the app's cover play button does.
      if (target.matches(".row[aria-current]")) player.toggle();
      else player.play(target.dataset.play);
      return;
    }
    const s = player.state;
    const act = target.dataset.act ?? "";
    const simple: Record<string, () => void> = {
      back: player.back,
      sidebar: () => {
        if (sheetOpener) setSheet(null);
        toggleSidebar();
      },
      nowplaying: () => (isNowView(s.view) ? player.back() : player.show("now")),
      toggle: player.toggle,
      previous: player.previous,
      next: player.next,
      notforme: player.notForMe,
      undo: player.undo,
      minimise: player.minimise,
      shuffle: player.toggleShuffle,
      repeat: player.cycleRepeat,
      maximise: () => windowAct(act),
      close: () => windowAct(act),
      // At zero, the button brings the sound back.
      mute: () => (s.volume === 0 ? player.setVolume(0.7) : player.toggleMute()),
      clear: () => target.getAttribute("aria-disabled") !== "true" && player.clearQueue(),
      // "Playing from" on Home's card: the demo's songs are a list of its own.
      source: () => {
        player.setQueueTab("next");
        if (compact) return setSheet(target);
        isNowView(s.view) ? player.toggleSide(true) : player.toggleQueue(true);
        focusQueueTab();
      },
    };
    if (simple[act]) simple[act]();
    else if (act === "lyrics") {
      // No lyrics for this song: a press says so under the song (the app's Lyrics tab).
      if (s.song && !s.song.lyrics.length) {
        if (!isNowView(s.view)) player.show("now");
        setAll(root, "[data-no-lyrics]", (el) => (el.textContent = el.textContent ? "" : "No lyrics for this song"));
      } else player.show(s.view === "lyrics" ? "now" : "lyrics");
    } else if (act === "queue") {
      // A narrow window: the sheet, over whatever page is open. Else on Now playing the side
      // panel; over a page, Up next.
      if (compact) setSheet(sheetOpener ? null : target);
      else isNowView(s.view) ? player.toggleSide() : player.toggleQueue();
    } else if (act === "like") {
      const wasLiked = !!s.song && s.liked.includes(s.song.id);
      player.toggleLike();
      // The heart pops when a like is added: the glyph at 0.8, back to 1 over t-fast.
      if (!wasLiked && !reduced()) {
        for (const svg of $$<SVGElement>(root, ".like svg")) {
          svg.animate([{ transform: "scale(0.8)" }, { transform: "scale(1)" }], {
            duration: 140,
            easing: "cubic-bezier(0.23, 1, 0.32, 1)",
          });
        }
      }
    }
  });

  const search = () => {
    // The songs found come out from under the sheet.
    if (sheetOpener) setSheet(null);
    player.search(searchInput.value);
  };
  searchInput.form!.addEventListener("submit", (e) => {
    e.preventDefault();
    search();
  });
  // A pasted link (or anything pasted) searches at once, as the app does.
  searchInput.addEventListener("paste", () => setTimeout(search, 0));
  // An emptied field takes what it found with it.
  searchInput.addEventListener("input", () => {
    if (!searchInput.value && last.view === "search" && last.query) player.search("");
  });

  seek.addEventListener("input", () => player.seek(Number(seek.value)));
  // The time under the pointer, above the seek line.
  seekLine.addEventListener("pointermove", (e) => {
    const song = player.state.song;
    if (!song) return;
    const r = seekLine.getBoundingClientRect();
    const f = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    seekTip.textContent = formatTime(f * song.durationMs);
    const w = seekTip.offsetWidth;
    const local = f * seekLine.offsetWidth;
    seekTip.style.transform = `translateX(${Math.round(local - w / 2)}px)`;
  });

  volume.addEventListener("input", () => player.setVolume(Number(volume.value) / 100));
  // Upright, its Left and Right go the other way in Firefox and WebKit, its Home and End in WebKit.
  volume.addEventListener("keydown", (e) => {
    const v = player.state.volume;
    const to = ({ ArrowLeft: v - 0.01, ArrowRight: v + 0.01, Home: 0, End: 1 } as Record<string, number>)[e.key];
    if (to === undefined || e.altKey || e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    player.setVolume(to);
  });
  // The wheel over the slider: 5 % a notch, as the app's.
  volumeWrap.addEventListener(
    "wheel",
    (e) => {
      if (!e.deltaY) return;
      e.preventDefault();
      const notch = e.deltaMode === 1 ? e.deltaY / 3 : e.deltaY / 100;
      player.setVolume(player.state.volume - notch * 0.05);
    },
    { passive: false },
  );

  // The toast leaves after a few seconds, unless the pointer rests on it.
  toast.addEventListener("pointerenter", () => holdToast(true, player));
  toast.addEventListener("pointerleave", () => holdToast(false, player));

  // --- Drawing the state ----------------------------------------------------------------
  const keepFocus = (fallback: string) => {
    const active = document.activeElement as HTMLElement | null;
    if (active && root.contains(active) && active.offsetParent === null) $$(root, fallback).find((el) => el.offsetParent)?.focus();
  };

  let instant = true; // the first placement doesn't glide in

  const fill = (list: HTMLElement | null, ids: string[], current: string | null) => {
    if (!list) return;
    // The row with the keys is drawn anew: they stay at its place, or go to Play.
    const at = [...list.children].indexOf(document.activeElement!);
    list.replaceChildren(
      ...ids
        .flatMap((id) => songs.filter((s) => s.id === id))
        .map((s) => songRow(rowTemplate, s, s.id === current)),
    );
    if (at >= 0) ((list.children[at] ?? list.lastElementChild ?? $(root, ".play")) as HTMLElement).focus();
  };

  /** What this window keeps showing while it's driven from outside (data-outside-view). */
  const kept = root.closest<HTMLElement>("[data-outside-view]")?.dataset.outsideView as View | undefined;

  function render(s: PlayerState) {
    const outside = s.transport === "external";
    if (s.transport !== last.transport) {
      root.dataset.transport = s.transport;
      last.queueOpen = undefined;
      sheetOpener = null;
      last.transport = s.transport;
    }
    const view = outside && kept ? kept : s.view;
    const song = s.song;
    const songChanged = (song?.id ?? null) !== last.song;

    if (view !== last.view) {
      if (sheetOpener) {
        sheetOpener = null;
        coverPage(false);
      }
      // Measure both layouts without the last glide. Restoring from the
      // tray shows the requested view immediately.
      const back = outside && last.minimised && !s.minimised;
      const browse = !isNowView(view);
      const [distance, speed] = turn?.() ?? [1, 0];
      turn = undefined;
      const from = !back && !browse && last.view && isNowView(last.view) && !reduced() && sleeve.map(box);
      const wait = from && view === "now" && Number(getComputedStyle(lyricsPanel).opacity) ? 73 : 0;
      root.dataset.view = view;
      setAll(root, '[data-chrome="browse"]', (el) => (el.hidden = !browse));
      for (const pane of $$(root, "[data-pane]")) {
        const name = pane.dataset.pane;
        pane.hidden = name === "now" ? browse : name !== view;
      }
      for (const fit of fits) fit(); // before the page is drawn
      setAll(root, "[data-page]", (el) => (el.ariaCurrent = el.dataset.page === view && !el.hasAttribute("data-liked-link") ? "page" : null));
      // (No sidebar in a narrow window: the search field.)
      keepFocus(browse ? ".side-item, [data-search-input]" : ".back");
      last.line = undefined; // re-glide once the lines are laid out again
      last.queueOpen = undefined;

      if (from && from[0].width) {
        const k = box(root).width / root.offsetWidth;
        // The cover keeps moving while visible words fade. Use Reveal
        // (30/s), then the mean pace of its two returning edges (42, 48).
        // Each spring starts with the position and speed of the last one.
        const sample = (ms: number) => {
          let d = distance, v = speed;
          const step = (time: number, target: number, rate: number) => {
            const x = d - target;
            const travel = (v + rate * x) * time;
            const decay = Math.exp(-rate * time);
            d = target + (x + travel) * decay;
            v = (v - rate * travel) * decay;
          };
          if (wait) step(Math.min(ms, wait), 1, .03);
          step(Math.max(0, ms - wait), 0, wait ? .045 : .03);
          return [1 - d, -v];
        };
        const frames = Array.from({ length: 81 }, (_, i) => 1 - sample(i * 1000 / 240)[0]);
        const moves = sleeve.map((el, i) => {
          const a = from[i], b = box(el);
          const transform = frames.map((f) =>
            `translate(${(a.x - b.x) * f / k}px, ${(a.y - b.y) * f / k}px) scale(${1 + (a.width / b.width - 1) * f})`,
          );
          return el.animate(i ? { transform, "--np-rest": frames } : { transform }, 1000 / 3);
        });
        turn = () => {
          const ms = Number(moves[0].currentTime);
          for (const move of moves) move.cancel();
          if (ms < 333) return sample(ms);
        };
      }
      if (back) for (const a of root.getAnimations({ subtree: true })) if (a instanceof CSSTransition) a.finish();
    }

    // The lyrics toggles: pressed while the lyrics show. A song without lyrics keeps the cover
    // view and the toggles say "No lyrics", never pressed; the note under the song is only for
    // a press on them, and goes with the song.
    const hasLyrics = !!song?.lyrics.length;
    if (view !== last.view || songChanged) {
      const showing = view === "lyrics" && hasLyrics;
      if (!showing) for (const m of menus) if (m.matches(".languages")) m.open = false;
      setAll(root, "[data-lyrics-toggle]", (el) => el.setAttribute("aria-pressed", String(showing)));
      setAll(root, "[data-lyrics-tip]", (el) => (el.textContent = !hasLyrics ? "No lyrics" : showing ? "Hide lyrics" : "Lyrics"));
    }
    if (songChanged) setAll(root, "[data-no-lyrics]", (el) => (el.textContent = ""));

    if (s.lyricsOn !== last.lyricsOn) root.dataset.lyricsOn = String(s.lyricsOn);

    // The app's own theme ("Make it yours"): until one is picked, the window follows the page.
    const theme = s.themeSet ? s.theme : "";
    if (theme !== last.theme) {
      if (theme) root.dataset.theme = theme;
      else delete root.dataset.theme;
      last.theme = theme;
    }

    // The song's colour restyles the whole window: an unseen one takes it when it comes back
    // into view (render runs again then), not with every song change.
    if (song && !root.hasAttribute("data-away") && root.style.getPropertyValue("--song") !== song.colour) root.style.setProperty("--song", song.colour);
    if (songChanged && song) {
      root.dataset.hasLyrics = String(hasLyrics);
      for (const img of $$<HTMLImageElement>(root, "[data-bar-cover], [data-np-cover], [data-resume-cover]")) {
        img.src = song.cover;
      }
      setAll(root, "[data-bar-title], [data-np-title], [data-resume-title]", (el) => (el.textContent = song.title));
      // "Album, year" under the artist; no line for a track without an album.
      setAll(root, "[data-np-album]", (el) => {
        el.title = albumLine(song);
        el.hidden = !song.album;
      });
      setAll(root, "[data-np-release]", (el) => (el.textContent = song.album?.title ?? ""));
      setAll(root, "[data-np-year]", (el) => (el.textContent = song.album ? `, ${song.album.year}` : ""));
      setAll(root, "[data-bar-artist], [data-np-artist], [data-resume-artist]", (el) => (el.textContent = song.artist));
      setAll(root, "[data-band-album]", (el) => (el.textContent = song.album ? `${song.album.title} · ${song.album.year}` : ""));
      setAll(root, "[data-band-face]", (el) => (el.textContent = song.artist[0]));
      setAll(root, "[data-bar-duration]", (el) => (el.textContent = formatTime(song.durationMs)));
      setAll(root, "[data-comments]", (el) => (el.hidden = el.dataset.comments !== song.id));
      setAll(root, "[data-similar]", (el) => (el.textContent = `Similar to ${song.title}`));
      setAll(root, "[data-row], .song-shelf .card", (el) => (el.ariaCurrent = el.dataset.play === song.id ? "true" : null));
      // Replacing a focused row or lyric would drop the keyboard back onto the page.
      const related = $(root, "[data-related-list]")!;
      if (related.contains(document.activeElement) || sideLines.contains(document.activeElement)) focusQueueTab();
      fill(related, player.related().map((r) => r.id), song.id);
      seek.max = String(song.durationMs);
      // Reuse server-rendered lines on the initial mount when they already match this song.
      if (last.song !== undefined || root.dataset.song !== song.id || !lines.children.length) {
        lines.replaceChildren(...linesWithSource(song));
      }
      root.dataset.song = song.id;
      last.sideSong = undefined;
      sideFollower.release();
      last.sideShown = false; // placed at once on the new lines once they show
      follower.release();
      // Start at the top until the new song's first placement.
      follower.follow(-1, true);
      instant = true;
      last.line = undefined;
      last.second = undefined;
      last.liked = undefined;
      setGlow(song.colour);
    }

    if (pitch.checked !== s.pitch) pitch.checked = s.pitch;
    if (last.speed !== s.speed) {
      speed.valueAsNumber = last.speed = s.speed;
      speed.setAttribute("aria-valuetext", `${s.speed}×`);
      setAll(root, "[data-rate]", (el) => (el.textContent = `${s.speed}×`));
      root.toggleAttribute("data-normal", s.speed === 1);
      for (const b of rates) b.setAttribute("aria-pressed", String(+b.value === s.speed));
    }

    if (s.playing !== last.playing) {
      root.dataset.playing = String(s.playing);
      const label = s.playing ? "Pause" : "Play";
      $(root, "[data-play-label]")!.ariaLabel = label;
      $(root, "[data-play-text]")!.textContent = label;
      last.second = undefined;
    }

    if (song) {
      // The progress (the bar's line and its thumb) runs on the
      // compositor: one linear animation from here to the song's end, started again only when
      // the song, play, the place or the page shown changes. Nothing is restyled or laid out
      // per frame, and a line that isn't rendered (a page not shown) waits for its page.
      const run = moving(s) && !root.hasAttribute("data-away");
      const runKey = `${song.id}|${run}|${s.jumps}|${s.retimes}|${view}`;
      if (runKey !== last.run) {
        const fraction = Math.min(1, s.positionMs / song.durationMs);
        const left = (song.durationMs - s.positionMs) / s.speed;
        // Restarted on the next frame with every other line, reads before writes (lines.ts).
        setAll(root, "[data-progress]", (el) => runLine({ el, prop: "transform", ends: () => [`scaleX(${fraction})`, "scaleX(1)"], ms: left, run }));
        // The thumb shows only while the line is pointed at or focused, and runs only then: an
        // unseen element's animation isn't given to the compositor, and would restyle the page
        // every frame. In pixels of its line; the line changing width, or the pointer coming
        // or going, starts it again (below).
        const ends = (): [string, string] => {
          const w = track.clientWidth;
          return [`${(fraction * w).toFixed(2)}px 0`, `${w}px 0`];
        };
        // Pointed at or focused: it runs; otherwise it only takes its place.
        runLine({ el: thumb, prop: "translate", ends, ms: left, run: run && seekLine.matches(":hover, :focus-within") });
        last.run = runKey;
      }
      const second = Math.floor(s.positionMs / 1000);
      if (second !== last.second) {
        const at = formatTime(s.positionMs);
        setAll(root, "[data-bar-time]", (el) => (el.textContent = at));
        seek.value = String(s.positionMs);
        seek.setAttribute("aria-valuetext", `${at} of ${formatTime(song.durationMs)}`);
        last.second = second;
      }
      const line = readingLine(s);
      // Out of view the lines wait (each mark is a colour fade, each glide a move).
      if (line !== last.line && !root.hasAttribute("data-away") && !lyricsAway) {
        markLines(lines, line);
        if (view === "lyrics") {
          follower.follow(line, instant);
          instant = false;
        }
        last.line = line;
      }
      const liked = s.liked.includes(song.id);
      if (liked !== last.liked) {
        setAll(root, '[data-act="like"]', (el) => {
          el.setAttribute("aria-pressed", String(liked));
          el.setAttribute("aria-label", liked ? "Remove like" : "Like");
        });
        last.liked = liked;
      }
    }

    if (s.shuffle !== last.shuffle) {
      setAll(root, '[data-act="shuffle"]', (el) => {
        el.setAttribute("aria-pressed", String(s.shuffle));
        el.setAttribute("aria-label", s.shuffle ? "Shuffle on" : "Shuffle off");
      });
      last.shuffle = s.shuffle;
    }
    if (s.repeat !== last.repeat) {
      setAll(root, '[data-act="repeat"]', (el) => {
        el.dataset.repeat = s.repeat;
        el.setAttribute("aria-pressed", String(s.repeat !== "off"));
        el.setAttribute("aria-label", s.repeat === "one" ? "Repeat this song" : s.repeat === "all" ? "Repeat the list" : "Repeat off");
      });
      last.repeat = s.repeat;
    }

    if (s.volume !== last.volume || s.muted !== last.muted) {
      const silent = s.muted || s.volume === 0;
      root.dataset.muted = String(silent);
      volumeWrap.style.setProperty("--vol", String(s.volume));
      const percent = Math.round(s.volume * 100);
      if (Number(volume.value) !== percent) volume.value = String(percent);
      volume.setAttribute("aria-valuetext", silent ? "Muted" : `${percent} %`);
      setAll(root, '[data-act="mute"]', (el) => el.setAttribute("aria-label", silent ? "Unmute" : "Mute"));
      last.volume = s.volume;
      last.muted = s.muted;
    }

    if (s.queueOpen !== last.queueOpen || s.sideOpen !== last.sideOpen) {
      // Changing columns can clamp the scroll position during layout.
      // Measure before either moves, then restore against the final height.
      const page = $(root, ".page:not([hidden])");
      const top = page?.scrollTop;
      labelToggle();
      root.dataset.queueOpen = String(!compact && s.queueOpen);
      root.dataset.sideOpen = String(s.sideOpen);
      // Driven from outside, the sheet goes by the player's state alone.
      const sheet = compact && (outside ? s.queueOpen && !isNowView(view) : !!sheetOpener);
      const shown = compact ? sheet : isNowView(view) ? s.sideOpen : s.queueOpen;
      if (sheet) root.dataset.sheet = "true";
      else delete root.dataset.sheet;
      coverPage(sheet);
      if (!shown && queuePanel.contains(document.activeElement)) queueButton.focus({ preventScroll: true });
      queuePanel.hidden = !shown;
      if (top) page!.scrollTop = top;
      queueButton.setAttribute("aria-pressed", String(shown));
      last.queueOpen = s.queueOpen;
      last.sideOpen = s.sideOpen;
    }
    // The tabs: while the full lyrics view shows the lines (or with lyrics off) the Lyrics tab
    // steps aside and Up next takes its place; the visitor's tab comes back after, as the app's.
    const lyricsTab = s.lyricsOn && !(view === "lyrics" && hasLyrics);
    const tab: QueueTab = s.queueTab === "lyrics" && !lyricsTab ? "next" : s.queueTab;
    const tabs = `${tab}|${lyricsTab}`;
    if (tabs !== last.tabs) {
      setAll(root, "[data-tab]", (el) => {
        el.setAttribute("aria-selected", String(el.dataset.tab === tab));
        el.tabIndex = el.dataset.tab === tab ? 0 : -1;
        if (el.dataset.tab === "lyrics") el.hidden = !lyricsTab;
      });
      setAll(root, "[data-tab-panel]", (el) => (el.hidden = el.dataset.tabPanel !== tab));
      keepFocus(".queue [data-tab='next']");
      last.tabs = tabs;
    }

    // Up next: the song playing, pinned, then the songs after it in the queue; Clear drops
    // those, and then there's nothing up next.
    const at = song ? songs.findIndex((x) => x.id === song.id) : -1;
    const queue = `${at}|${s.queueEnd}`;
    if (queue !== last.queue) {
      $$(root, '[data-tab-panel="next"] [data-row]').forEach((row, i) => {
        const li = row.closest("li");
        if (li) li.hidden = i < at || i >= s.queueEnd;
      });
      const none = at + 1 >= s.queueEnd;
      const after = songs.slice(at + 1, s.queueEnd);
      // How much is left, the line under the song for those before it, and Home's next three.
      setAll(root, "[data-left]", (el) => (el.textContent = songsLeft(after, el.dataset.left)));
      setAll(root, "[data-earlier]", (el) => {
        el.hidden = at < 1;
        el.firstChild!.textContent = `${at} earlier song${at > 1 ? "s" : ""}`;
      });
      fill($(root, "[data-band-rows]"), after.slice(0, 3).map((x) => x.id), null);
      setAll(root, "[data-band-all]", (el) => (el.textContent = `Show all ${after.length}`));
      setAll(root, ".band-next", (el) => (el.hidden = none));
      setAll(root, "[data-up-empty]", (el) => (el.hidden = !none));
      setAll(root, '[data-act="clear"]', (el) => el.setAttribute("aria-disabled", String(none)));
      // Only a hidden row or Home's hidden list can lose focus here. Checking
      // offsetParent on Next would force layout in the middle of the song change.
      if (document.activeElement?.closest("[hidden]")) keepFocus('[data-act="clear"]');
      last.queue = queue;
    }

    // The Lyrics tab's lines follow the song while they're on screen; placed at once when the
    // tab opens (hidden, they have no layout to follow by).
    // The panel is narrower over a page than beside Now playing, so the lines re-wrap there:
    // a move between the two places them again too.
    const onNow = isNowView(view);
    const sideShown = hasLyrics && tab === "lyrics" && !s.minimised && !queuePanel.hidden;
    if (sideShown && song) {
      if (last.sideSong !== song.id) {
        sideLines.replaceChildren(...linesWithSource(song));
        last.sideSong = song.id;
        last.sideLine = undefined;
      }
      const line = readingLine(s);
      const fresh = !last.sideShown || onNow !== last.sideOnNow;
      if (fresh || line !== last.sideLine) {
        markLines(sideLines, line);
        sideFollower.follow(line, fresh);
        last.sideLine = line;
      }
    }
    last.sideShown = sideShown;
    last.sideOnNow = onNow;

    const history = s.history.join();
    if (history !== last.history) {
      fill($(root, "[data-history-list]"), s.history, song?.id ?? null);
      last.history = history;
    }
    const likedList = s.liked.join() + "|" + (song?.id ?? "");
    if (likedList !== last.likedList) {
      fill($(root, "[data-liked-list]"), s.liked, song?.id ?? null);
      setAll(root, "[data-liked-empty]", (el) => (el.hidden = s.liked.length > 0));
      last.likedList = likedList;
    }

    if ((s.toast?.id ?? null) !== last.toast) {
      toast.hidden = !s.toast;
      if (s.toast) toastText.textContent = s.toast.text;
      last.toast = s.toast?.id ?? null;
    }

    if (view === "search" && (s.query !== last.query || (s.result?.id ?? null) !== last.result)) {
      $(root, "[data-search-result]")!.replaceChildren(...(s.result ? [songRow(rowTemplate, s.result, s.result.id === song?.id)] : []));
      $(root, "[data-search-empty]")!.hidden = !!s.result || !s.query;
      if (searchInput.value !== s.query) searchInput.value = s.query;
      last.query = s.query;
      last.result = s.result?.id ?? null;
    }

    last.view = view;
    last.song = song?.id ?? null;
    last.playing = s.playing;
    last.minimised = s.minimised;
    last.lyricsOn = s.lyricsOn;
  }

  // Its first drawing (a window wired late, as it comes near) catches up with the player at
  // once: no line fading to its colour, nothing easing on a clock of its own.
  root.classList.add("theme-quiet");
  // Make it yours catches up when it comes into view. A change of transport
  // (turning a phone) or a copy with keyboard focus still needs an immediate update.
  player.subscribe((s) => {
    if (inWindow || s.transport !== last.transport || !root.hasAttribute("data-away") || root.contains(document.activeElement)) render(s);
  });
  requestAnimationFrame(() => requestAnimationFrame(() => root.classList.remove("theme-quiet")));
}

function placeCopy(clone: HTMLElement, host: HTMLElement) {
  const id = host.dataset.replicaHost!;
  const prefix = `${clone.id}-`;
  for (const el of [clone, ...clone.querySelectorAll("*")]) {
    for (const attr of ["id", "aria-describedby", "aria-controls", "aria-labelledby"]) {
      const val = el.getAttribute(attr);
      if (val?.startsWith(prefix)) el.setAttribute(attr, val.replace(prefix, `${id}-`));
    }
  }
  clone.id = id;
  $(clone, '[data-pane="now"]')!.ariaLabel = host.dataset.nowLabel!;
  host.replaceChildren(clone);
}

export function bindReplicas(): Player | null {
  if (shared) return shared;
  const hero = $(document, "[data-replica]");
  if (!hero) return null;
  const active = (on: boolean) => document.documentElement.toggleAttribute("data-inactive", !on);
  active(document.hasFocus());
  window.addEventListener("focus", () => active(true));
  window.addEventListener("blur", () => active(false));
  const player = createPlayer(songs, {
    initial: {
      songId: hero.dataset.song,
      positionMs: Number(hero.dataset.at),
      view: hero.dataset.view as View,
      playing: false,
    },
  });
  shared = player;
  // Make it yours is the one copy. Keep the pristine markup before wiring
  // the main window, then use that same copy when its section arrives.
  const host = $(document, "[data-replica-host]");
  if (host) {
    const copy = hero.cloneNode(true) as HTMLElement;
    const wire = () => {
      if (host.contains(copy)) return;
      near.disconnect();
      document.removeEventListener("released", released);
      placeCopy(copy, host);
      bindReplica(copy, player);
    };
    const near = new IntersectionObserver(
      (entries) => { if (entries.some((e) => e.isIntersecting)) wire(); },
      { rootMargin: "100% 0px" },
    );
    const released = (e: Event) => { if ((e as CustomEvent<Element>).detail.contains(host)) wire(); };
    near.observe(host);
    document.addEventListener("released", released);
    if ("requestIdleCallback" in window) requestIdleCallback(wire, { timeout: 4000 });
    else setTimeout(wire, 1500);
  }
  bindReplica(hero, player);
  const live = $(document, "[data-toast-live]")!;
  let toastId: number | null = null;
  player.subscribe((s) => {
    const id = s.toast?.id ?? null;
    if (id === toastId) return;
    toastId = id;
    live.textContent = s.toast?.text ?? "";
    if (s.toast) armToast(player);
    else {
      // Gone (Undo, or its time): a pointer that rested on it can't leave it any more.
      clearTimeout(toastTimer);
      toastHeld = false;
    }
  });
  bindAudio(player);
  return player;
}
