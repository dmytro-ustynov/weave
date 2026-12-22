(() => {
  const esc = (s) => (window.CSS && CSS.escape ? CSS.escape(s) : s.replace(/[^\w-]/g, '\\$&'));
  const selector = (el) => {
    if (el.id) return '#' + esc(el.id);
    const name = el.getAttribute('name');
    if (name) return el.tagName.toLowerCase() + '[name="' + name.replace(/"/g, '\\"') + '"]';
    const parts = [];
    for (let e = el; e && e.nodeType === 1 && parts.length < 6; e = e.parentElement) {
      if (e.id) { parts.unshift('#' + esc(e.id)); break; }
      let i = 1;
      for (let s = e.previousElementSibling; s; s = s.previousElementSibling) if (s.tagName === e.tagName) i++;
      parts.unshift(e.tagName.toLowerCase() + ':nth-of-type(' + i + ')');
    }
    return parts.join(' > ');
  };
  const visible = (el) => {
    const r = el.getBoundingClientRect();
    const st = getComputedStyle(el);
    return r.width > 0 && r.height > 0 && st.visibility !== 'hidden' && st.display !== 'none';
  };
  const sensitive = (el) => el.type === 'password' || el.type === 'hidden' ||
    (el.getAttribute('autocomplete') || '').toLowerCase().split(/\s+/).some(token =>
      token === 'one-time-code' || token === 'current-password' ||
      token === 'new-password' || token.startsWith('cc-'));
  const label = (el, masked) => (el.getAttribute('aria-label') ||
    (!masked && (el.innerText || el.value)) || el.placeholder || el.title || '').trim().slice(0, 80);
  const nodes = document.querySelectorAll('a[href], button, input, textarea, select, [role=button], [role=link], [onclick], [contenteditable=true]');
  const elements = [];
  for (const el of nodes) {
    if (elements.length >= 150) break;
    if (!visible(el)) continue;
    const masked = sensitive(el);
    const item = { tag: el.tagName.toLowerCase(), selector: selector(el), text: label(el, masked) };
    if (masked) {
      // Keep the same marker even for empty fields without reading their contents.
      item.value = '•••';
      item.filled = true;
    }
    if (el.type) item.type = el.type;
    if (el.href) item.href = el.href;
    if (el.getAttribute('role')) item.role = el.getAttribute('role');
    if (el.disabled) item.disabled = true;
    elements.push(item);
  }
  return {
    url: location.href,
    title: document.title,
    text: (document.body ? document.body.innerText : '').replace(/\s+\n/g, '\n').slice(0, 3000),
    elements,
  };
})()
