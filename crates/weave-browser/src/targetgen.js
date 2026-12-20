  // ---- shared by the recorder and the picker: a target for an element ----
  // The finder (find.js) is filled in when the script is built.
  const weaveFind = __WEAVE_FIND__;
  const targetFor = (el) => {
    let t = weaveFind.call(el, null, 'describe');
    if (window.top !== window) {
      // Inside a frame: name the <iframe> too. A same-origin parent can do
      // that properly; a cross-origin one gets a guess from our address.
      let frame = null;
      try {
        if (window.frameElement && parent.__weaveTargetFor) frame = parent.__weaveTargetFor(window.frameElement);
      } catch (e) { /* cross-origin parent */ }
      if (!frame) frame = `iframe[src*="${(location.host + location.pathname).replace(/"/g, '\\"')}"]`;
      if (typeof t === 'string') t = { css: t };
      t = Object.assign({}, t, { frame });
    }
    return t;
  };
  try {
    Object.defineProperty(window, '__weaveTargetFor', { value: targetFor, configurable: true, enumerable: false });
  } catch (e) { /* already there */ }
