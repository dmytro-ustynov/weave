// Weave element picker. Outlines the element under the mouse; a click picks
// it (the page never sees the click) and leaves a target for it in
// `window.__weavePicked` as JSON, or "cancel" after Escape. Works in the
// page and in same-origin frames.
(() => {
  const weaveFind = __WEAVE_FIND__;
  if (window.__weavePickerStop) window.__weavePickerStop();

  const pickTarget = (el) => {
    let t = weaveFind.call(el, null, 'describe');
    const w = el.ownerDocument.defaultView;
    if (w !== window && w.frameElement) {
      if (typeof t === 'string') t = { css: t };
      t = Object.assign({}, t, { frame: pickTarget(w.frameElement) });
    }
    return t;
  };

  const box = document.createElement('div');
  box.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;border:2px solid #e5484d;' +
    'background:rgba(229,72,77,.08);border-radius:3px;display:none;';
  const tag = document.createElement('div');
  tag.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;background:#e5484d;color:#fff;' +
    'font:12px/1.4 system-ui,sans-serif;padding:1px 6px;border-radius:3px;display:none;max-width:60vw;' +
    'white-space:nowrap;overflow:hidden;text-overflow:ellipsis;';
  document.documentElement.append(box, tag);

  // Every same-origin window: this one and its frames, nested.
  const windows = [];
  const collect = (w) => {
    windows.push(w);
    for (let i = 0; i < w.frames.length; i++) {
      try { if (w.frames[i].document) collect(w.frames[i]); } catch (e) { /* cross-origin */ }
    }
  };
  collect(window);

  const elementAt = (e) => {
    const path = e.composedPath ? e.composedPath() : [e.target];
    return path.find((n) => n && n.nodeType === 1) || null;
  };
  // Position in the top window, adding the offsets of the frames on the way.
  const topRect = (el) => {
    const r = el.getBoundingClientRect();
    let x = r.left, y = r.top;
    for (let w = el.ownerDocument.defaultView; w !== window && w.frameElement; w = w.parent) {
      const fr = w.frameElement.getBoundingClientRect();
      x += fr.left + w.frameElement.clientLeft;
      y += fr.top + w.frameElement.clientTop;
    }
    return { x, y, w: r.width, h: r.height };
  };

  const onMove = (e) => {
    const el = elementAt(e);
    if (!el) return;
    const r = topRect(el);
    Object.assign(box.style, { display: 'block', left: `${r.x - 2}px`, top: `${r.y - 2}px`, width: `${r.w}px`, height: `${r.h}px` });
    const id = el.id ? `#${el.id}` : '';
    tag.textContent = `${el.tagName.toLowerCase()}${id}`;
    Object.assign(tag.style, { display: 'block', left: `${Math.max(0, r.x)}px`, top: `${Math.max(0, r.y - 22)}px` });
  };
  const block = (e) => {
    e.preventDefault();
    e.stopPropagation();
    e.stopImmediatePropagation();
  };
  const onClick = (e) => {
    block(e);
    const el = elementAt(e);
    if (!el) return;
    let picked;
    try { picked = JSON.stringify(pickTarget(el)); } catch (err) { picked = JSON.stringify({ error: String(err) }); }
    window.__weavePicked = picked;
    stop();
  };
  const onKey = (e) => {
    if (e.key !== 'Escape') return;
    block(e);
    window.__weavePicked = 'cancel';
    stop();
  };
  const events = [
    ['mousemove', onMove], ['click', onClick], ['mousedown', block], ['mouseup', block],
    ['pointerdown', block], ['pointerup', block], ['dblclick', block], ['keydown', onKey],
  ];
  for (const w of windows) for (const [k, f] of events) w.addEventListener(k, f, true);
  const stop = () => {
    for (const w of windows) for (const [k, f] of events) { try { w.removeEventListener(k, f, true); } catch (e) { /* frame gone */ } }
    box.remove();
    tag.remove();
    delete window.__weavePickerStop;
  };
  Object.defineProperty(window, '__weavePickerStop', { value: stop, configurable: true, enumerable: false });
  return true;
})()
