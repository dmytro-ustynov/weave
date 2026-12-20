// Weave recorder. Watches what the user does in the page and reports each
// action through the `__weaveRecord` CDP binding. Runs in every document.
(() => {
  if (window.__weaveRecorder) return;
  Object.defineProperty(window, '__weaveRecorder', { value: true, enumerable: false });
  // In a new document the CDP binding can appear a moment after this
  // script runs, so queue actions until it is there.
  const queue = [];
  const flushQueue = () => {
    if (typeof window.__weaveRecord !== 'function') return false;
    while (queue.length) {
      try { window.__weaveRecord(queue.shift()); } catch {}
    }
    return true;
  };
  const send = (a) => {
    queue.push(JSON.stringify({ ...a, at: Date.now() }));
    flushQueue();
  };
  let tries = 0;
  const wait = setInterval(() => { if (flushQueue() || ++tries > 200) clearInterval(wait); }, 25);
  if (window.top === window) send({ kind: 'load', url: location.href });

/*__WEAVE_TARGETGEN__*/

  const isTextField = (el) =>
    (el instanceof HTMLInputElement &&
      !['checkbox', 'radio', 'submit', 'button', 'reset', 'file', 'image', 'range', 'color'].includes(el.type)) ||
    el instanceof HTMLTextAreaElement ||
    (el instanceof HTMLElement && el.isContentEditable);

  // Typing is reported once per field, with the final value.
  const pending = new Map();
  const flush = (el) => {
    if (!pending.has(el)) return;
    pending.delete(el);
    const value = el.isContentEditable ? el.innerText : el.value;
    const sensitive = el.type === 'password';
    // Passwords never leave the page; the step gets an input reference.
    send({ kind: 'type', target: targetFor(el), text: sensitive ? '' : value, sensitive });
  };
  const flushAll = () => [...pending.keys()].forEach(flush);

  addEventListener('input', (e) => {
    const el = e.target;
    if (isTextField(el)) pending.set(el, true);
  }, true);
  addEventListener('change', (e) => {
    const el = e.target;
    if (isTextField(el)) return flush(el);
    if (el instanceof HTMLSelectElement) send({ kind: 'select', target: targetFor(el), value: el.value });
  }, true);
  addEventListener('focusout', (e) => flush(e.target), true);
  addEventListener('keydown', (e) => {
    if (['Enter', 'Tab', 'Escape'].includes(e.key)) {
      flushAll();
      send({ kind: 'press', key: e.key });
    }
  }, true);
  // A click on a <label> also clicks its control; replaying both would
  // toggle a checkbox twice.
  let lastLabel = null;
  addEventListener('click', (e) => {
    const el = e.target instanceof Element ? e.target : null;
    if (!el || !e.isTrusted) return;
    if (lastLabel && lastLabel.control === el && Date.now() - lastLabel.at < 100) return;
    const label = el.closest('label');
    lastLabel = label ? { control: label.control, at: Date.now() } : null;
    // Clicking into a text field is implied by typing into it.
    if (isTextField(el) || el instanceof HTMLSelectElement || el instanceof HTMLOptionElement) return;
    flushAll();
    // Report the interactive element, not the icon inside it.
    const target = el.closest('a, button, input, label, select, [role="button"], [onclick], summary') || el;
    send({ kind: 'click', target: targetFor(target) });
  }, true);
  addEventListener('beforeunload', flushAll, true);
})();
