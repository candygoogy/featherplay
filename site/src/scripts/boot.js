// Base.astro loads this blocking script verbatim before first paint.
(() => {
  const root = document.documentElement;
  const data = root.dataset;
  const app = "app" in data;
  const ua = navigator.userAgent;
  const is = (query) => matchMedia(query).matches;
  let t;
  try {
    t = localStorage.getItem("fp-theme");
  } catch (e) {}
  // (Its button's icon is the choice made: none is auto.)
  if (t === "dark" || t === "light") data.choice = t;
  else t = is("(prefers-color-scheme: light)") ? "light" : "dark";
  data.theme = t;
  root.classList.add("js", "booting");
  // A script of the page that can't come: a phone shows in place what its sheet would (`data-phone-less`).
  addEventListener("error", (e) => e.target.src && e.target.type === "module" && (data.phoneLess = ""), true);

  // The styles below the opening (astro.config.mjs) are here, or can't come: the page shows without them.
  const below = new Promise((ok) => {
    for (const type of ["load", "error"])
      document.addEventListener(type, (e) => {
        if (e.target.matches("[data-below]")) ok(root.style.setProperty("--below-anim", "none"));
      }, true);
  });

  const afterPaint = (fn) => requestAnimationFrame(() => requestAnimationFrame(fn));
  addEventListener("DOMContentLoaded", () => afterPaint(() => root.classList.remove("booting")));

  // Wait for the bar's measured state when landing below the opening.
  let again;
  try {
    again = /^(?:reload|back)/.test(performance.getEntriesByType("navigation")[0]?.type);
    const hash = location.hash.slice(1);
    let left = 0;
    try {
      left = +sessionStorage.getItem("fp-y:" + location.pathname);
    } catch (e) {}
    if (again) data.again = "";
    const back = again && left > 0;
    const linked = !again && hash && hash !== "top";
    if (linked || back) data.landAway = "";
    // A link to a section, or a scrolled page come back to: the body stays hidden until the styles below
    // the opening are here, then lands in its place. (Come back to at the top, it stays there.)
    if (app && (back || (linked && !/^(?:song-player|journey-)/.test(hash)))) {
      data.waitBelow = "";
      const go = () => {
        if (back) return scrollTo(0, left);
        try {
          const to = document.getElementById(decodeURIComponent(hash));
          // (A phone has put a question, and its sheet, in place itself: below/index.ts.)
          if (!to.closest(".faq-group") || !is("(width < 761px)")) to.scrollIntoView();
        } catch (e) {}
      };
      const land = () => {
        go();
        delete data.waitBelow;
        if (back) {
          // Firefox can anchor to fallback text and shift the saved position when the font
          // arrives. Pause anchoring through that layout without delaying the page.
          data.restoring = "";
          afterPaint(go);
          document.fonts.ready.then(() => afterPaint(() => delete data.restoring));
        }
      };
      // WebKit can withhold the first animation frame until the font arrives.
      addEventListener("DOMContentLoaded", () => below.then(() => webkit ? land() : afterPaint(land)));
    }
    // WebKit can shift the scroll position when deferred sections gain their real heights.
    const webkit = /AppleWebKit/.test(ua) && !/Chrome|Chromium|Edg|OPR/.test(ua);
    if (app && !again && !linked && !webkit) root.classList.add("split");
  } catch (e) {}

  // Chrome reports x86_64 on Linux ARM, so check the platform too.
  try {
    const arch = (navigator.platform || "") + " " + ua;
    let os = "";
    if (/Windows NT/.test(ua) && !/Windows Phone|Xbox/.test(ua)) os = "windows";
    else if (/Linux/.test(ua) && !/Android|CrOS/.test(ua))
      os = /aarch64|arm64/i.test(arch) ? "linux-arm" : /x86_64|amd64/i.test(arch) || !/arm|i[3-6]86/i.test(arch) ? "linux" : "";
    // A phone or a tablet, however wide its screen: the download passes the link on first. (An iPad says it's a Mac.)
    if (/Android|iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)) data.handheld = "";
    if (os) {
      data.os = os;
      addEventListener("DOMContentLoaded", () => {
        for (const get of document.querySelectorAll("[data-get-" + os + "]")) get.setAttribute("href", get.getAttribute("data-get-" + os));
      });
    }
  } catch (e) {}

  if (!app) return;

  // Warm the Windows player fonts now to save a system font lookup during layout.
  if (data.os === "windows") {
    try {
      const c = document.createElement("canvas").getContext("2d");
      for (const w of [400, 600, 700]) {
        c.font = w + ' 12px "Segoe UI Variable Text", "Segoe UI", system-ui';
        c.measureText("featherplay 0:00");
      }
    } catch (e) {}
  }

  // Reserve the journey's height too: its stage is pinned where it can move and be drawn, and where a
  // phone's screen has the room (journey.ts keeps to the same): between what the system covers.
  const roomy = () => {
    // At 360 px the widest row of covers just clears the navigation.
    if (!is("(width < 761px)")) return is("(height >= 360px)");
    const probe = root.appendChild(document.createElement("i"));
    probe.style.cssText = "position:fixed;inset:0 0 auto;height:calc(100svh - env(safe-area-inset-top,0px) - max(12px,env(safe-area-inset-bottom,0px) - (100lvh - 100svh)))";
    const { offsetWidth: w, offsetHeight: h } = probe;
    probe.remove();
    return h >= Math.max(584, 0.76 * w + 291, 1.25 * w - 12);
  };
  // A page left while it was the plain one, its scene having failed (journey.ts), comes back as that: the
  // browser returns to the same place, which on the longer page is another stop. A new visit tries again.
  try {
    if (!again) sessionStorage.removeItem("fp-plain");
    else if (sessionStorage.getItem("fp-plain")) data.plain = "";
  } catch (e) {}
  if (
    !("plain" in data) &&
    "WebGL2RenderingContext" in window &&
    is("(prefers-reduced-motion: no-preference)") &&
    roomy()
  )
    data.journey = "";
  // Such a page keeps the first screen of the pinned one on an upright phone (phone.css).
  const hold = () => is("(width < 761px)") && (data.held = "");
  if ("plain" in data && roomy()) hold();
  // Whether the first action on a phone shares the link or copies it.
  if (navigator.share) data.share = "";

  // Reserve the story's height. Restore the static view if the player scripts fail.
  if (is("(min-width: 761px) and (min-height: 600px) and (prefers-reduced-motion: no-preference)"))
    data.story = "";
  else data.shapes = "";
  const checkStory = () => {
    if ("journey" in data && !("journeyLive" in data)) {
      hold();
      delete data.journey;
    }
    const win = document.querySelector("[data-window]");
    const first = document.querySelector("[data-first]");
    const ran = (!win || win.classList.contains("placed")) && (!first || first.hasAttribute("data-shown"));
    if (!win || !ran || !("storyLive" in data)) delete data.story;
    if (!ran) {
      root.classList.remove("js", "split");
      delete data.shapes;
    }
  };
  // (The desktop's own script comes after the page's: home.ts says when.)
  const whenStarted = () => ("starting" in data ? addEventListener("started", checkStory, { once: true }) : checkStory());
  addEventListener("load", () => afterPaint(() => setTimeout(whenStarted)));
})();
