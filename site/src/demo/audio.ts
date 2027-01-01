// Sound for the demo (src/data/song-types.ts `clip`: the name is
// from when the site played short excerpts; each one is now the whole song): nothing loads until
// the visitor presses play, and then only the playing song. It follows the player's clock (play,
// pause, the song) and its volume and mute; every `[data-sound]` switch on the page shows while a
// song with sound is current and mutes or unmutes it. Below, "the clip" is the playing song's sound file.
//
// It moves the clip only when the position jumps (a seek, another song, a restart:
// `state.jumps`), never on the clock's ticks, so a clip that's still loading isn't seeked over
// and over. The clock in turn keeps to the clip (`heard`, given to the store's followSound): it
// waits while the clip loads or buffers, however long that takes (the clock never runs ahead of
// what's heard), ends the song where the clip ended, and is set back to the clip when the two
// drift apart. When the browser refuses to start it (its autoplay rules),
// the demo goes on muted and the Sound switch shows it; pressing Sound is a gesture, and tries
// again. A hidden tab stops the clock (player.ts), and the sound with it; both go on together
// when the tab shows again.

import type { Song } from "../data/songs";
import type { Heard, Player, PlayerState } from "./player";

/** Waiting longer than this for a clip to sound (a network that stalls), it's asked to play
 *  again; the clock keeps waiting. Only a clip that fails (an error) leaves the clock on its own. */
export const WAIT_MS = 4000;

/** The slice of an audio element the binding uses (tests give it a fake). */
export type AudioLike = Pick<
  HTMLAudioElement,
  "src" | "playbackRate" | "preservesPitch" | "currentTime" | "volume" | "muted" | "paused" | "seeking" | "ended" | "readyState" | "error" | "preload" | "play" | "pause" | "canPlayType" | "addEventListener"
>;

export type AudioOptions = {
  /** Makes the audio element, on the first press of play (default: `new Audio()`). */
  create?: () => AudioLike;
  now?: () => number;
  hidden?: () => boolean;
};

/** The app's slider is 0..1 and its engine applies a perceptual curve. */
export const loudness = (s: Pick<PlayerState, "volume" | "muted">) => (s.muted || s.volume === 0 ? 0 : Math.pow(s.volume, 2));

export function bindAudio(player: Player, options: AudioOptions = {}): { render(s: PlayerState): void; heard(): Heard } | null {
  const hasDom = typeof document !== "undefined";
  const create = options.create ?? (typeof Audio === "undefined" ? null : () => new Audio());
  if (!create) return null;
  const now = options.now ?? (() => performance.now());
  const hidden = options.hidden ?? (() => hasDom && document.hidden);

  let audio: AudioLike | null = null;
  let format: keyof NonNullable<Song["clip"]> = "m4a";
  let src = "";
  let jumps = -1;
  let wasOn = false;
  let wasSilent = false;
  /** The clip ended before the clock did: the clock ends the song there. */
  let ended = false;
  /** The browser refused to start it: the clock runs on its own until Sound is pressed. */
  let refused = false;
  /** When the clip was last asked to sound from a new place, for WAIT_MS. */
  let askedAt = -Infinity;
  const switches = hasDom ? [...document.querySelectorAll<HTMLButtonElement>("[data-sound]")] : [];
  for (const b of switches) b.addEventListener("click", () => player.toggleMute());

  /** Sounding is wanted: playing, the page shown, and the clip not run out. */
  const wanted = (s: PlayerState) => s.playing && !hidden();

  const start = (el: AudioLike) => {
    askedAt = now();
    refused = false;
    el.play().catch((e: unknown) => {
      // The browser said no (no gesture it accepts): carry on silently, and say so.
      if ((e as DOMException)?.name !== "NotAllowedError") return;
      refused = true;
      if (!player.state.muted) player.toggleMute();
    });
  };

  const make = () => {
    const el = create();
    // WebKit can report Opus support but stall before loading WebM metadata.
    // Prefer M4A when MP4 support is definite. Probe once, outside the playback loop.
    if (el.canPlayType("audio/mp4") !== "probably" && el.canPlayType('audio/webm; codecs="opus"')) format = "opus";
    // Made on the first press of play: from here on, the clip may load.
    el.preload = "auto";
    el.addEventListener("ended", () => {
      ended = true;
    });
    // Paused from outside the demo (the system took the sound away, a headset unplugged): the
    // demo pauses too, as the app follows a pause from the system's controls.
    el.addEventListener("pause", () => {
      const s = player.state;
      if (el.ended || ended || el.seeking || el.readyState < 3 || !wanted(s) || !s.song?.clip) return;
      if (s.song.clip[format] === src) player.pause();
    });
    return el;
  };

  let shown = "";
  const render = (s: PlayerState) => {
    const clip = s.song?.clip;
    const silent = s.muted || s.volume === 0;
    // The switches change only with the song or the sound (the store speaks every frame).
    const key = `${!!clip}|${silent}`;
    if (key !== shown) {
      shown = key;
      for (const b of switches) {
        b.hidden = !clip;
        b.setAttribute("aria-pressed", String(!silent));
        b.dataset.on = String(!silent);
      }
    }
    const on = wanted(s);
    if (!clip) {
      if (audio && !audio.paused) audio.pause();
      wasOn = on;
      return;
    }
    if (!audio) {
      if (!s.playing) return;
      audio = make();
    }
    const want = clip[format];
    const jumped = s.jumps !== jumps || want !== src;
    if (want !== src) {
      src = want;
      audio.src = want;
    }
    if (audio.playbackRate !== s.speed) audio.playbackRate = s.speed;
    audio.preservesPitch = !s.pitch;
    audio.volume = loudness(s);
    audio.muted = silent;
    if (jumped) {
      jumps = s.jumps;
      ended = false;
      audio.currentTime = s.positionMs / 1000;
    }
    if (!on) {
      if (!audio.paused) audio.pause();
    } else if (audio.paused && !ended) {
      // Start only on a change: play pressed, the page shown again, a jump, or sound turned back
      // on; never every frame, so a refused or ended clip isn't retried on each tick.
      const unmuted = wasSilent && !silent;
      if (!wasOn || jumped || unmuted) {
        // Started again after a pause or a refused start: from where the clock is now, not
        // from where the clip stopped.
        if (!jumped) audio.currentTime = s.positionMs / 1000;
        start(audio);
      }
    }
    wasOn = on;
    wasSilent = silent;
  };

  /** What the clock keeps to: the clip's place while it's sounding, "wait" while it loads or
   *  buffers, "ended" where it ran out, null when it has nothing to say. */
  const heard = (): Heard => {
    const s = player.state;
    const el = audio;
    const clip = s.song?.clip;
    if (!el || !clip || !s.playing || refused || el.error || clip[format] !== src) return null;
    if (ended || el.ended) return "ended";
    if (el.paused || el.seeking || el.readyState < 3) {
      // Stalled a while: ask again (a play() the network dropped), and go on waiting.
      if (now() - askedAt > WAIT_MS) {
        if (el.paused && !el.seeking) start(el);
        else askedAt = now();
      }
      return "wait";
    }
    askedAt = now();
    return el.currentTime * 1000;
  };

  player.subscribe(render);
  player.followSound(heard);
  // A hidden tab stops the clock without a word from the store (player.ts): the sound stops too,
  // and starts again with the clock when the tab shows.
  if (hasDom) document.addEventListener("visibilitychange", () => render(player.state));
  // Scrolling on doesn't pause it: the song plays on down the page, as the app plays on in the
  // tray, with the bar's capsule, the media keys and the system's controls in reach.
  return { render, heard };
}
