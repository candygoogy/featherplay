// The demo's one player store. Every place on the page that shows featherplay (the window,
// the pieces, the lyric card, Make it yours, the Download card) reads and drives this.
// Time is a clock that runs on animation frames while a song plays and the page is
// visible, and stands still otherwise. Sound, where a song has a clip, is a separate listener
// (src/demo/audio.ts) that follows this clock, and the clock keeps to what it hears
// (`followSound`): it waits while the clip isn't sounding yet (loading, buffering) and is set
// back to the sound when the two drift apart. A song without a clip runs on the clock alone.

import type { Song } from "../data/songs";

/** Now playing (cover or lyrics), or one of the pages the sidebar and the search open. */
export type View = "home" | "now" | "lyrics" | "search" | "library" | "explore" | "history" | "stats";
export type Theme = "dark" | "light";
export type Repeat = "off" | "all" | "one";
/** Who has the play button: the app's own player bar, or something outside its window (outside.ts). */
export type Transport = "own" | "external";
export type QueueTab = "next" | "lyrics" | "comments" | "related";

export const isNowView = (v: View) => v === "now" || v === "lyrics";

export type Toast = { id: number; text: string; action?: "undo" };

export type PlayerState = {
  song: Song | null;
  playing: boolean;
  positionMs: number;
  speed: number;
  pitch: boolean;
  view: View;
  minimised: boolean;
  lyricsOn: boolean;
  /** The lyrics' timing, moved for a song (the lyrics menu's Timing), in ms by song id:
   *  positive, the lines come later. Every lyric view on the page keeps to it. */
  nudges: Record<string, number>;
  theme: Theme;
  /** False until the visitor picks a theme for the app ("Make it yours"); till then it follows the page. */
  themeSet: boolean;
  /** The search field's text and what it found (Search view). */
  query: string;
  result: Song | null;
  /** Songs liked, and marked "Not for me", by id. */
  liked: string[];
  disliked: string[];
  shuffle: boolean;
  repeat: Repeat;
  /** 0..1, as the app's volume slider; `muted` is the mute button. */
  volume: number;
  muted: boolean;
  /** The Up next panel beside a browse page (Now playing always has it), and its tab. */
  queueOpen: boolean;
  queueTab: QueueTab;
  /**
   * The queue: the demo's songs up to this index (exclusive). Up next shows the song playing
   * and the ones after it, up to here; Clear brings it to the song playing, as the app's
   * Clear drops every song after it. Playing a song from the demo's list queues all of it.
   */
  queueEnd: number;
  /** Now playing's side panel (Up next, Lyrics, Comments, Related): the bar's Up next button hides and
   *  shows it there, and the page keeps the choice. */
  sideOpen: boolean;
  /** Songs played, the latest first (the History page). */
  history: string[];
  /** The toast over the bar ("Marked as not for me", Undo), or none. */
  toast: Toast | null;
  /**
   * Counts the times the position jumped (a seek, another song, a restart), not the clock's
   * ticks: the sound follows the clock and re-syncs only when this changes, and what draws
   * progress from the clock starts again.
   */
  jumps: number;
  /** Speed changes, drift corrections and buffering restart the progress animations. */
  retimes: number;
  /** Playing, but waiting for the clip to sound (loading, buffering): the clock holds where it
   *  is, and what draws progress holds with it. */
  waiting: boolean;
  transport: Transport;
};

/** What the sound says at one of the clock's steps: where it is (ms), that the clock should wait
 *  for it ("wait": loading, buffering), that the clip ended there ("ended"), or nothing (null: no
 *  sound, the clock runs on its own). */
export type Heard = number | "wait" | "ended" | null;

export type Player = {
  readonly state: PlayerState;
  readonly songs: Song[];
  play(id: string): void;
  pause(): void;
  resume(): void;
  toggle(): void;
  next(): void;
  previous(): void;
  seek(ms: number): void;
  /** Sets the song and the position, paused, without playing it (the tour's "Start over"). */
  cue(id: string, positionMs: number): void;
  show(view: View): void;
  /** Back from Now playing to the page it was opened from. */
  back(): void;
  setSpeed(rate: number, pitch: boolean): void;
  setLyrics(on: boolean): void;
  /** The playing song's lines moved to `ms` (later when positive), as the lyrics menu's Timing. */
  setNudge(ms: number): void;
  /** The app's own theme; "page" goes back to following the page's. */
  setTheme(theme: Theme | "page"): void;
  minimise(): void;
  restore(): void;
  search(text: string): Song | null;
  toggleLike(id?: string): void;
  /** Rates the song "Not for me" and skips it; the toast offers Undo. */
  notForMe(): void;
  undo(): void;
  dismissToast(): void;
  toggleShuffle(): void;
  cycleRepeat(): void;
  setVolume(v: number): void;
  toggleMute(): void;
  toggleQueue(open?: boolean): void;
  setQueueTab(tab: QueueTab): void;
  /** Up next's Clear: no songs after the one playing. */
  clearQueue(): void;
  /** Hides or shows Now playing's side panel. */
  toggleSide(open?: boolean): void;
  /** The songs Related shows for the current one. */
  related(): Song[];
  subscribe(fn: (s: PlayerState) => void): () => void;
  /** Runs several changes as one: subscribers hear of them once, after the last. */
  together(changes: () => void): void;
  /** Call when the page's visibility changes (the default wiring does it for you). */
  visibilityChanged(): void;
  /**
   * What the visitor actually hears (src/demo/audio.ts), asked at each of the clock's steps while
   * a song plays. While it answers with a place, the clock keeps to it; while it says "wait",
   * the clock holds; null leaves the clock to run on its own.
   */
  followSound(source: (() => Heard) | null): void;
  setTransport(transport: Transport): void;
};

/** How far the clock may drift from the sound before it's set back to it: a few frames, so
 *  the small differences of two clocks read a step apart never set it back over and over. */
export const SOUND_DRIFT_MS = 250;

export type PlayerOptions = {
  now?: () => number;
  raf?: (cb: (t: number) => void) => number;
  caf?: (id: number) => void;
  visible?: () => boolean;
  random?: () => number;
  initial?: { songId?: string; positionMs?: number; view?: View; playing?: boolean };
};

export const DEMO_LINK = /music\.example\/watch\?v=([\w-]+)/i;
export const NOT_FOR_ME_TOAST = "Marked as not for me";

const fold = (s: string) =>
  s
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/&/g, "and")
    .replace(/[^\p{L}\p{N}\p{M}]+/gu, " ")
    .trim();

export function createPlayer(songs: Song[], options: PlayerOptions = {}): Player {
  const hasDom = typeof window !== "undefined" && typeof document !== "undefined";
  const now = options.now ?? (() => performance.now());
  // The clock's next step: by default only when something it shows can change (the next lyric
  // line, the next whole second, the song's end; four times a second at least, to keep to the
  // sound), not every animation frame: what moves smoothly with it (the progress lines, the
  // thumb) runs on the compositor, so the page rests between steps. Tests give it frames.
  const raf =
    options.raf ??
    ((cb) => window.setTimeout(() => cb(now()), state.song ? nextEventDelay(state.song, clockNow(), nudgeOf(state), state.speed) : 250));
  const caf = options.caf ?? ((id) => clearTimeout(id));
  const visible = options.visible ?? (() => !hasDom || document.visibilityState === "visible");
  const random = options.random ?? Math.random;

  const init = options.initial ?? {};
  const first = init.songId ? (songs.find((s) => s.id === init.songId) ?? null) : null;
  const state: PlayerState = {
    song: first,
    playing: false,
    positionMs: first ? Math.max(0, init.positionMs ?? 0) : 0,
    view: init.view ?? "home",
    minimised: false,
    lyricsOn: true,
    speed: 1,
    pitch: false,
    nudges: {},
    theme: "dark",
    themeSet: false,
    query: "",
    result: null,
    liked: [],
    disliked: [],
    shuffle: false,
    repeat: "off",
    volume: 0.7,
    muted: false,
    queueOpen: false,
    queueTab: "next",
    queueEnd: songs.length,
    sideOpen: true,
    history: first ? [first.id] : [],
    toast: null,
    jumps: 0,
    retimes: 0,
    waiting: false,
    transport: "own",
  };

  const listeners = new Set<(s: PlayerState) => void>();
  /** Inside together(): the changes wait to be told, and whether there were any. */
  let held = false;
  let changed = false;
  const emit = () => {
    if (held) return void (changed = true);
    for (const fn of listeners) fn(state);
  };

  // The clock starts a new interval on a seek, a speed change or a resync.
  let frame: number | null = null;
  let since = 0;
  let base = 0;
  let browseView: View = isNowView(state.view) ? "home" : state.view;
  let toastId = 0;
  let undoTo: { song: Song; positionMs: number } | null = null;

  let sound: (() => Heard) | null = null;

  const running = () => state.playing && state.song !== null && visible();

  /** Where the clock is now (it stands still while it waits for the sound). */
  const clockNow = (t = now()) => (state.waiting ? base : base + (t - since) * state.speed);

  const stopClock = () => {
    if (frame !== null) caf(frame);
    frame = null;
  };

  /** Not waiting for the sound any more (paused, moved, stopped). */
  const unwait = () => {
    if (!state.waiting) return;
    state.waiting = false;
    state.retimes++;
  };

  const step = () => {
    frame = null;
    if (!running() || !state.song) return;
    const t = now();
    const heard = sound?.() ?? null;
    if (heard === "wait") {
      // The clip isn't sounding yet (loading, buffering): the clock holds where it is.
      if (!state.waiting) {
        base = Math.min(clockNow(t), state.song.durationMs - 1);
        state.waiting = true;
        state.retimes++;
      }
      since = t;
      state.positionMs = base;
      emit();
      frame = raf(step);
      return;
    }
    if (state.waiting) {
      // It sounds again: the clock runs on from where it held.
      state.waiting = false;
      state.retimes++;
      since = t;
    }
    state.positionMs = clockNow(t);
    if (heard === "ended") {
      // The clip ran out a moment before the clock: the song ends here.
      state.positionMs = state.song.durationMs;
    } else if (heard !== null && Math.abs(heard - state.positionMs) > SOUND_DRIFT_MS) {
      // Keep to the sound: a clip that started late or stalled. Not a jump (the sound isn't sent
      // back to itself), but the progress lines run on from here, not from where the clock had
      // them.
      base = Math.max(0, heard);
      since = t;
      state.positionMs = base;
      state.retimes++;
    }
    if (state.positionMs >= state.song.durationMs) {
      // The song ended: again (repeat one), or on to the next, as the app's queue would.
      if (state.repeat === "one") {
        state.positionMs = 0;
        state.jumps++;
        startClock();
        emit();
        return;
      }
      // The end of the queue, with repeat off: it stops there, as the app's queue does.
      // Shuffle plays on through the whole list; after a Clear the queue ends here all the same.
      const last = indexOf(state.song) === state.queueEnd - 1;
      const cleared = state.queueEnd < songs.length;
      if (last && state.repeat === "off" && (!state.shuffle || cleared)) {
        state.positionMs = state.song.durationMs;
        state.playing = false;
        unwait();
        emit();
        return;
      }
      goTo(nextIndex());
      return;
    }
    emit();
    frame = raf(step);
  };

  function startClock() {
    stopClock();
    // Started again from a place (play, a jump, the page shown again): the sound says anew
    // whether it's there yet.
    unwait();
    if (!running()) return;
    since = now();
    base = state.positionMs;
    frame = raf(step);
  }

  const indexOf = (song: Song) => songs.findIndex((s) => s.id === song.id);
  const nextIndex = () => {
    if (!state.song) return 0;
    const at = indexOf(state.song);
    const end = state.queueEnd;
    if (state.shuffle && end > 1) {
      const pick = Math.floor(random() * (end - 1));
      return pick >= at ? pick + 1 : pick;
    }
    // Nothing after it: back to the queue's first song.
    return at + 1 < end ? at + 1 : 0;
  };

  function goTo(index: number) {
    const i = ((index % songs.length) + songs.length) % songs.length;
    const song = songs[i];
    state.song = song;
    state.queueEnd = Math.max(state.queueEnd, i + 1);
    state.positionMs = 0;
    state.playing = true;
    state.jumps++;
    state.history = [song.id, ...state.history.filter((id) => id !== song.id)];
    startClock();
    emit();
  }

  /** Next and Previous. Pressed in the app they play. Pressed outside it, a paused song's
   *  neighbour stays paused too. */
  function turnTo(index: number) {
    const end = state.queueEnd;
    if (index < 0) index = end - 1;
    if (state.transport === "own" || state.playing) return goTo(index);
    // cue normally restores the whole list. A skip stays in the queue, even after Clear.
    player.together(() => {
      player.cue(songs[index].id, 0);
      state.queueEnd = end;
    });
  }

  const toggleIn = (list: string[], id: string, on: boolean) =>
    on ? (list.includes(id) ? list : [...list, id]) : list.filter((x) => x !== id);

  const player: Player = {
    state,
    songs,
    play(id) {
      const song = songs.find((s) => s.id === id);
      if (!song) return;
      if (state.song?.id === id && !state.playing) return player.resume();
      // From the demo's list: all of it is the queue again.
      state.queueEnd = songs.length;
      goTo(indexOf(song));
    },
    pause() {
      if (!state.playing) return;
      if (frame !== null && state.song) state.positionMs = Math.min(clockNow(), state.song.durationMs - 1);
      stopClock();
      state.playing = false;
      unwait();
      emit();
    },
    resume() {
      if (!state.song || state.playing) return;
      // Ended (the list stopped there): play starts the song over.
      if (state.positionMs >= state.song.durationMs) {
        state.positionMs = 0;
        state.jumps++;
      }
      state.playing = true;
      startClock();
      emit();
    },
    toggle() {
      if (!state.song) return goTo(0);
      if (state.playing) player.pause();
      else player.resume();
    },
    next() {
      turnTo(nextIndex());
    },
    previous() {
      if (state.song && state.positionMs > 3000) return player.seek(0);
      turnTo(state.song ? indexOf(state.song) - 1 : 0);
    },
    seek(ms) {
      if (!state.song) return;
      state.positionMs = Math.max(0, Math.min(Math.round(ms), state.song.durationMs - 1));
      state.jumps++;
      startClock();
      emit();
    },
    cue(id, positionMs) {
      const song = songs.find((s) => s.id === id);
      if (!song) return;
      stopClock();
      unwait();
      state.song = song;
      state.queueEnd = songs.length;
      state.playing = false;
      state.positionMs = Math.max(0, Math.min(Math.round(positionMs), song.durationMs - 1));
      state.jumps++;
      emit();
    },
    show(view) {
      const next: View = view === "lyrics" && !state.lyricsOn ? "now" : view;
      if (next === state.view) return;
      if (!isNowView(next)) browseView = next;
      state.view = next;
      emit();
    },
    back() {
      player.show(isNowView(state.view) ? browseView : "home");
    },
    setSpeed(rate, pitch) {
      // Finish the old interval before changing its slope. The audio never seeks here.
      if (state.speed !== rate) {
        if (frame !== null) {
          const t = now();
          base = state.positionMs = Math.min(clockNow(t), state.song!.durationMs - 1);
          since = t;
        }
        state.speed = rate;
        state.retimes++;
        if (frame !== null) {
          caf(frame);
          frame = raf(step);
        }
      }
      state.pitch = pitch;
      emit();
    },
    setLyrics(on) {
      state.lyricsOn = on;
      if (!on && state.view === "lyrics") state.view = "now";
      emit();
    },
    setNudge(ms) {
      if (!state.song) return;
      const to = Math.max(-MAX_NUDGE_MS, Math.min(MAX_NUDGE_MS, Math.round(ms)));
      if (to === nudgeOf(state)) return;
      state.nudges = { ...state.nudges, [state.song.id]: to };
      // The clock's next step comes at the moved line, not the old one (from where it is now).
      if (frame !== null) {
        state.positionMs = Math.min(clockNow(), state.song.durationMs - 1);
        startClock();
      }
      emit();
    },
    setTheme(theme) {
      if (theme === "page") {
        if (!state.themeSet) return;
        state.themeSet = false;
      } else {
        if (state.theme === theme && state.themeSet) return;
        state.theme = theme;
        state.themeSet = true;
      }
      emit();
    },
    together(changes) {
      if (held) return changes();
      held = true;
      changed = false;
      try {
        changes();
      } finally {
        held = false;
        if (changed) emit();
      }
    },
    minimise() {
      if (state.minimised) return;
      state.minimised = true;
      emit();
    },
    restore() {
      if (!state.minimised) return;
      state.minimised = false;
      emit();
    },
    search(text) {
      const query = text.trim();
      state.query = query;
      state.view = "search";
      browseView = "search";
      const link = query.match(DEMO_LINK);
      let found: Song | null = null;
      if (link) {
        found = songs.find((s) => s.id === link[1]) ?? null;
      } else if (fold(query)) {
        const q = fold(query);
        found = songs.find((s) => fold(`${s.title}\n${s.artist}\n${s.album?.title ?? ""}`).includes(q)) ?? null;
      }
      state.result = found;
      emit();
      return found;
    },
    toggleLike(id) {
      const target = id ?? state.song?.id;
      if (!target) return;
      const on = !state.liked.includes(target);
      state.liked = toggleIn(state.liked, target, on);
      if (on) state.disliked = toggleIn(state.disliked, target, false);
      emit();
    },
    notForMe() {
      const song = state.song;
      if (!song) return;
      undoTo = { song, positionMs: state.positionMs };
      state.disliked = toggleIn(state.disliked, song.id, true);
      state.liked = toggleIn(state.liked, song.id, false);
      state.toast = { id: ++toastId, text: NOT_FOR_ME_TOAST, action: "undo" };
      goTo(nextIndex());
    },
    undo() {
      if (!undoTo) return;
      const { song, positionMs } = undoTo;
      undoTo = null;
      state.disliked = toggleIn(state.disliked, song.id, false);
      state.toast = null;
      state.song = song;
      state.queueEnd = Math.max(state.queueEnd, indexOf(song) + 1);
      state.positionMs = positionMs;
      state.playing = true;
      state.jumps++;
      startClock();
      emit();
    },
    dismissToast() {
      if (!state.toast) return;
      state.toast = null;
      undoTo = null;
      emit();
    },
    toggleShuffle() {
      state.shuffle = !state.shuffle;
      emit();
    },
    cycleRepeat() {
      state.repeat = state.repeat === "off" ? "all" : state.repeat === "all" ? "one" : "off";
      emit();
    },
    setVolume(v) {
      const volume = Math.max(0, Math.min(1, v));
      if (volume === state.volume && !(volume > 0 && state.muted)) return;
      state.volume = volume;
      if (volume > 0) state.muted = false;
      emit();
    },
    toggleMute() {
      state.muted = !state.muted;
      emit();
    },
    toggleQueue(open) {
      const next = open ?? !state.queueOpen;
      if (next === state.queueOpen) return;
      state.queueOpen = next;
      emit();
    },
    setQueueTab(tab) {
      if (tab === state.queueTab) return;
      state.queueTab = tab;
      emit();
    },
    clearQueue() {
      if (!state.song) return;
      const end = indexOf(state.song) + 1;
      if (end === state.queueEnd) return;
      state.queueEnd = end;
      emit();
    },
    toggleSide(open) {
      const next = open ?? !state.sideOpen;
      if (next === state.sideOpen) return;
      state.sideOpen = next;
      emit();
    },
    related() {
      // "Similar to" the current song: the others, the nearest in colour first (a demo stand-in
      // for the service's suggestions, stable for each song).
      const cur = state.song;
      if (!cur) return [];
      const hue = (hex: string) => {
        const n = parseInt(hex.slice(1), 16);
        const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => v / 255);
        const max = Math.max(r, g, b);
        const min = Math.min(r, g, b);
        if (max === min) return 0;
        const d = max - min;
        const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
        return (h * 60 + 360) % 360;
      };
      const h0 = hue(cur.colour);
      const dist = (s: Song) => {
        const d = Math.abs(hue(s.colour) - h0);
        return Math.min(d, 360 - d);
      };
      return songs.filter((s) => s.id !== cur.id).sort((a, b) => dist(a) - dist(b));
    },
    subscribe(fn) {
      listeners.add(fn);
      fn(state);
      return () => listeners.delete(fn);
    },
    visibilityChanged() {
      if (!state.playing) return;
      if (visible()) {
        // The progress animations' timeline advanced while the playback clock stood still.
        state.retimes++;
        startClock();
      } else {
        if (frame !== null && state.song) state.positionMs = clockNow();
        stopClock();
      }
    },
    setTransport(transport) {
      if (transport === state.transport) return;
      state.transport = transport;
      emit();
    },
    followSound(source) {
      sound = source;
    },
  };

  if (init.playing && state.song) player.resume();
  if (hasDom && !options.visible) {
    document.addEventListener("visibilitychange", () => player.visibilityChanged());
  }
  return player;
}

// Line-timed lyrics start moving before the voice (lyrics/page/plan.rs).
const liftMs = (index: number) => index ? 200 : 440;

/** Wake for the next lift, sung line, whole second or song end, and at least
 *  every 250 ms to keep to the sound. */
export function nextEventDelay(song: Song, ms: number, nudgeMs = 0, speed = 1): number {
  let d = Math.min(250 * speed, 1000 - (Math.floor(ms) % 1000), song.durationMs - ms);
  for (let i = 0; i < song.lyrics.length; i++) {
    const until = song.lyrics[i].atMs + nudgeMs - ms;
    if (until > 0) {
      const lift = until - liftMs(i);
      d = Math.min(d, lift > 0 ? lift : until);
      break;
    }
  }
  return Math.max(1, Math.ceil(d / speed));
}

/** The line being sung at `ms`, or -1 before the first (and for songs without lyrics). */
export function currentLineIndex(song: Song, ms: number, reading = false): number {
  let index = -1;
  for (let i = 0; i < song.lyrics.length; i++) {
    if (song.lyrics[i].atMs <= ms + (reading ? liftMs(i) : 0)) index = i;
    else break;
  }
  return index;
}

/** The lyrics' timing moves this far either way (the app's lyrics.rs). */
export const MAX_NUDGE_MS = 10_000;

/** How far the playing song's lines are moved (0: on time). */
export function nudgeOf(s: Pick<PlayerState, "song" | "nudges">): number {
  return (s.song && s.nudges[s.song.id]) || 0;
}

/** The line being sung now, with the song's timing as the visitor moved it. */
export function lineNow(s: Pick<PlayerState, "song" | "nudges" | "positionMs">, reading = false): number {
  return s.song ? currentLineIndex(s.song, s.positionMs - nudgeOf(s), reading) : -1;
}

/** The strip and the timestamps in the player's other views stay on the voice. */
export const readingLine = (s: PlayerState) => lineNow(s, true);

/** The line under a song's lyrics: where they come from, as the app's credit line says it. */
export function lyricsSource(song: Song): string {
  return `Lyrics: ${song.lyricsBy}`;
}

/** Now playing's line under the artist: "album, year", or "" for a track without an album. */
export function albumLine(song: Song): string {
  return song.album ? `${song.album.title}, ${song.album.year}` : "";
}

/** How much is left: "5 songs, 16 min"; nothing with no songs. */
export function songsLeft(left: Song[], tail = ""): string {
  const n = left.length;
  return n ? `${n} song${n > 1 ? "s" : ""}${tail}, ${Math.round(left.reduce((ms, s) => ms + s.durationMs, 0) / 60000)} min` : "";
}

/** The song is moving: playing, and not waiting for its sound. What draws progress runs only then. */
export function moving(s: Pick<PlayerState, "playing" | "waiting">): boolean {
  return s.playing && !s.waiting;
}

/** A song's name where there is little room: without the version it is. */
export const short = (title: string): string => title.replace(" (Harmony)", "");

/** 0:00, as the app's bar shows it. */
export function formatTime(ms: number): string {
  const total = Math.floor(Math.max(0, ms) / 1000);
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}
