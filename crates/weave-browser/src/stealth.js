// Weave stealth patches. Runs in every document before the page's own
// scripts (Page.addScriptToEvaluateOnNewDocument). The engine replaces
// __WEAVE_CFG__ with the profile's fingerprint as JSON.
(() => {
  const CFG = __WEAVE_CFG__;
  if (window.__weaveStealth) return;
  Object.defineProperty(window, '__weaveStealth', { value: true, enumerable: false });

  // ---- make patched functions look native --------------------------------
  const nativeToString = Function.prototype.toString;
  const disguised = new WeakMap();
  const toString = function toString() {
    if (disguised.has(this)) return disguised.get(this);
    return nativeToString.call(this);
  };
  disguised.set(toString, nativeToString.call(nativeToString));
  Function.prototype.toString = toString;

  const patch = (obj, name, make) => {
    const desc = Object.getOwnPropertyDescriptor(obj, name);
    if (!desc || typeof desc.value !== 'function') return;
    const original = desc.value;
    const replacement = make(original);
    disguised.set(replacement, nativeToString.call(original));
    Object.defineProperty(obj, name, { ...desc, value: replacement });
  };
  const getter = (obj, name, value) => {
    const desc = Object.getOwnPropertyDescriptor(obj, name);
    if (!desc || !desc.get) return;
    const original = desc.get;
    const get = { [`get ${name}`]() { return typeof value === 'function' ? value.call(this, original) : value; } }[`get ${name}`];
    disguised.set(get, nativeToString.call(original));
    Object.defineProperty(obj, name, { ...desc, get });
  };

  // ---- seeded noise --------------------------------------------------------
  let seed = (CFG.noiseSeed ?? 0) >>> 0;
  const rand = (salt) => {
    // mulberry32 over seed ^ salt: the same input always gets the same noise.
    let t = (seed ^ Math.imul(salt | 0, 0x9e3779b1)) + 0x6d2b79f5;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };

  // ---- navigator -----------------------------------------------------------
  const Nav = Navigator.prototype;
  getter(Nav, 'webdriver', false);
  if (CFG.deviceMemory != null) getter(Nav, 'deviceMemory', CFG.deviceMemory);
  if (CFG.languages && CFG.languages.length) {
    const langs = Object.freeze([...CFG.languages]);
    getter(Nav, 'languages', langs);
  }

  // Headless Chrome has no window.chrome; real Chrome always does.
  if (!window.chrome) {
    Object.defineProperty(window, 'chrome', {
      value: { runtime: {}, app: { isInstalled: false }, csi() {}, loadTimes() {} },
      writable: true, enumerable: true, configurable: false,
    });
  }

  // Notifications report "denied" in headless while the permission API says
  // "prompt"; real browsers agree with each other.
  if (window.Permissions && Permissions.prototype.query) {
    patch(Permissions.prototype, 'query', (orig) => function query(desc) {
      if (desc && desc.name === 'notifications' && window.Notification) {
        const state = Notification.permission === 'default' ? 'prompt' : Notification.permission;
        return Promise.resolve(Object.setPrototypeOf({ state, name: 'notifications', onchange: null }, PermissionStatus.prototype));
      }
      return orig.call(this, desc);
    });
  }

  // ---- WebGL vendor and renderer ------------------------------------------
  if (CFG.webglVendor || CFG.webglRenderer) {
    const UNMASKED_VENDOR = 0x9245, UNMASKED_RENDERER = 0x9246;
    for (const C of [window.WebGLRenderingContext, window.WebGL2RenderingContext]) {
      if (!C) continue;
      patch(C.prototype, 'getParameter', (orig) => function getParameter(p) {
        if (p === UNMASKED_VENDOR && CFG.webglVendor) return CFG.webglVendor;
        if (p === UNMASKED_RENDERER && CFG.webglRenderer) return CFG.webglRenderer;
        return orig.call(this, p);
      });
    }
  }

  // ---- canvas, audio noise -------------------------------------------------
  if (CFG.noiseSeed != null) {
    const noisy = (data) => {
      // Flip the lowest bit of a few channels; invisible, but changes hashes.
      for (let i = 0; i < data.length; i += 4) {
        if (rand(i) < 0.02) data[i] ^= 1;
      }
      return data;
    };
    const C2D = window.CanvasRenderingContext2D;
    if (C2D) {
      patch(C2D.prototype, 'getImageData', (orig) => function getImageData(...a) {
        const img = orig.apply(this, a);
        noisy(img.data);
        return img;
      });
    }
    const withNoise = (canvas) => {
      const w = canvas.width, h = canvas.height;
      if (!w || !h) return canvas;
      let ctx;
      try { ctx = canvas.getContext('2d'); } catch { return canvas; }
      if (!ctx) return canvas; // WebGL canvas: leave it alone
      const copy = document.createElement('canvas');
      copy.width = w; copy.height = h;
      const cctx = copy.getContext('2d');
      const img = ctx.getImageData(0, 0, w, h); // already noisy via the patch above
      cctx.putImageData(img, 0, 0);
      return copy;
    };
    const HC = HTMLCanvasElement.prototype;
    patch(HC, 'toDataURL', (orig) => function toDataURL(...a) {
      return orig.apply(withNoise(this), a);
    });
    patch(HC, 'toBlob', (orig) => function toBlob(...a) {
      return orig.apply(withNoise(this), a);
    });

    if (window.AudioBuffer) {
      const touched = new WeakSet();
      patch(AudioBuffer.prototype, 'getChannelData', (orig) => function getChannelData(ch) {
        const data = orig.call(this, ch);
        if (!touched.has(data)) {
          touched.add(data);
          for (let i = 0; i < data.length; i += 100) data[i] += (rand(i + ch) - 0.5) * 1e-7;
        }
        return data;
      });
    }
  }

  // ---- screen ---------------------------------------------------------------
  if (CFG.screen) {
    const S = Screen.prototype;
    getter(S, 'availWidth', CFG.screen.w);
    getter(S, 'availHeight', CFG.screen.h - (CFG.screen.taskbar ?? 0));
    getter(S, 'colorDepth', 24);
    getter(S, 'pixelDepth', 24);
    getter(window, 'outerWidth', CFG.screen.w);
    getter(window, 'outerHeight', CFG.screen.h - (CFG.screen.taskbar ?? 0));
  }
})();
