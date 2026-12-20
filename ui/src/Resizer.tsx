import type { PointerEvent as ReactPointerEvent } from 'react';

/** The two resizable sidebars: the left tree and the step / scenario inspector on the right. */
type Side = 'left' | 'right';

const PANES: Record<Side, { cssVar: string; key: string; def: number; min: number; max: number }> = {
  left: { cssVar: '--left-w', key: 'weave-left-width', def: 220, min: 160, max: 560 },
  right: { cssVar: '--right-w', key: 'weave-right-width', def: 300, min: 220, max: 720 },
};

function clamp(side: Side, w: number): number {
  const p = PANES[side];
  // Never let one sidebar take more than half the window.
  const max = Math.min(p.max, Math.max(p.min, window.innerWidth / 2));
  return Math.round(Math.min(max, Math.max(p.min, w)));
}

function apply(side: Side, w: number) {
  document.documentElement.style.setProperty(PANES[side].cssVar, `${w}px`);
}

function current(side: Side): number {
  const v = parseFloat(getComputedStyle(document.documentElement).getPropertyValue(PANES[side].cssVar));
  return Number.isFinite(v) ? v : PANES[side].def;
}

/** Restore the widths saved by earlier sessions. Call once at start-up. */
export function loadPaneWidths() {
  for (const side of Object.keys(PANES) as Side[]) {
    const saved = Number(localStorage.getItem(PANES[side].key));
    if (saved > 0) apply(side, clamp(side, saved));
  }
}

/** A thin drag handle on the inner edge of a sidebar. Drag to resize, double-click to reset. */
export function Resizer({ side }: { side: Side }) {
  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX;
    const start = current(side);
    let last = start;
    const move = (ev: PointerEvent) => {
      const dx = ev.clientX - startX;
      last = clamp(side, side === 'left' ? start + dx : start - dx);
      apply(side, last);
    };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      document.body.classList.remove('resizing');
      localStorage.setItem(PANES[side].key, String(last));
    };
    document.body.classList.add('resizing');
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  };
  const reset = () => {
    localStorage.removeItem(PANES[side].key);
    document.documentElement.style.removeProperty(PANES[side].cssVar);
  };
  return (
    <div
      className={`resizer resizer-${side}`}
      role="separator"
      aria-orientation="vertical"
      title="Drag to resize, double-click to reset"
      onPointerDown={onPointerDown}
      onDoubleClick={reset}
    />
  );
}
