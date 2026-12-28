// Even opening a tiny context can take hundreds of milliseconds. Ask off the page's
// thread, and send back just the answer, never the name of the device.
const canvas = new OffscreenCanvas(1, 1);
const options = { alpha: false, antialias: false };
const gl = canvas.getContext("webgl2", { ...options, failIfMajorPerformanceCaveat: true });
// Both WARP and SwiftShader can accept the strict request, so read the name too. Chromium and
// Safari give it through the extension alone, Firefox directly. Where WebGL is unavailable
// the page tries its own canvas.
let name = gl?.getParameter(gl.RENDERER);
const info = name === "WebKit WebGL" && gl?.getExtension("WEBGL_debug_renderer_info");
if (info) name = gl?.getParameter(info.UNMASKED_RENDERER_WEBGL);
postMessage(gl
  ? /SwiftShader|Microsoft Basic Render Driver|llvmpipe|softpipe/i.test(name)
  : !!canvas.getContext("webgl2", options));
