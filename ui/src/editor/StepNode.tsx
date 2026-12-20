import type { CSSProperties } from 'react';
import { Handle, Position, type NodeProps } from '@xyflow/react';
import type { EdgeField } from '../types';
import { EDGE_STYLE, nodeLook, type NodeShape, type StepNodeT } from './graph';

function summary(params: Record<string, unknown> | undefined): string {
  if (!params) return '';
  const times = params.times !== undefined ? `${String(params.times)} times` : undefined;
  const pick =
    params.url ?? params.text ?? params.condition ?? params.while ?? times ?? params.items ?? params.value ?? params.query ?? params.script ?? params.target ?? params.path ?? params.name ?? params.input;
  if (pick === undefined) return typeof params.op === 'string' ? params.op : '';
  const text = typeof pick === 'string' ? pick : JSON.stringify(pick);
  const s = typeof params.op === 'string' ? `${params.op} ${text}` : text;
  return s.length > 42 ? s.slice(0, 40) + '…' : s;
}

/** Outlines drawn in a 100×100 box that stretches to the node. */
const POLYGONS: Partial<Record<NodeShape, string>> = {
  diamond: '50,0 100,50 50,100 0,50',
  hexagon: '10,0 90,0 100,50 90,100 10,100 0,50',
  parallelogram: '9,0 100,0 91,100 0,100',
  send: '0,0 86,0 100,50 86,100 0,100',
  octagon: '7,0 93,0 100,22 100,78 93,100 7,100 0,78 0,22',
};
const DOCUMENT_PATH = 'M0,0 H100 V88 C75,76 60,76 50,88 C40,100 25,100 0,88 Z';

function Shape({ shape }: { shape: NodeShape }) {
  const poly = POLYGONS[shape];
  if (poly || shape === 'document') {
    return (
      <svg className="shape" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
        {poly ? <polygon points={poly} /> : <path d={DOCUMENT_PATH} />}
      </svg>
    );
  }
  return <div className="shape" aria-hidden />;
}

/** Where each outgoing handle sits. A diamond branches from its corners. */
function handlePlace(shape: NodeShape, h: EdgeField, i: number, n: number): { position: Position; style: CSSProperties; label: CSSProperties } {
  if (shape === 'diamond') {
    if (h === 'then') return { position: Position.Bottom, style: { left: '50%' }, label: { left: 'calc(50% + 8px)', bottom: -16 } };
    if (h === 'else') return { position: Position.Right, style: { top: '50%' }, label: { left: 'calc(100% + 6px)', top: 'calc(50% - 18px)' } };
    if (h === 'onError') return { position: Position.Left, style: { top: '50%' }, label: { right: 'calc(100% + 6px)', top: 'calc(50% - 18px)' } };
  }
  const x = `${((i + 1) / (n + 1)) * 100}%`;
  return { position: Position.Bottom, style: { left: x }, label: { left: x, bottom: 1, transform: 'translateX(-50%)' } };
}

export function StepNode({ data, selected }: NodeProps<StepNodeT>) {
  const { step, isStart, handles, errors, warnings, debug, breakpoint, onToggleBreakpoint } = data;
  const family = step.type.split('.')[0];
  const { color, shape } = nodeLook(step);
  const isEnd = shape === 'circle';
  const cls = [
    'step-node',
    `shape-${shape}`,
    `fam-${family}`,
    selected ? 'selected' : '',
    debug ? `dbg-${debug}` : '',
    errors.length ? 'has-error' : warnings.length ? 'has-warning' : '',
  ]
    .filter(Boolean)
    .join(' ');
  const sum = summary(step.params);
  const endMessage = isEnd && typeof step.params?.message === 'string' ? step.params.message : '';
  const tip = [...errors, ...warnings].join('\n') || step.note || endMessage || '';
  const logMark = (step.log || step.logError) && (
    <span className="log-mark" title={[step.log && `log: ${step.log}`, step.logError && `on error: ${step.logError}`].filter(Boolean).join('\n')}>
      📝
    </span>
  );
  return (
    <div className={cls} style={{ '--c': color } as CSSProperties} title={tip}>
      <Shape shape={shape} />
      {isStart && (
        <div className="start-pin" title="The scenario starts here">
          <span>▶</span>
        </div>
      )}
      <Handle type="target" position={Position.Top} />
      <button
        className={breakpoint ? 'bp on' : 'bp'}
        title={breakpoint ? 'Remove breakpoint' : 'Pause here when debugging'}
        onClick={(e) => {
          e.stopPropagation();
          onToggleBreakpoint?.(step.id);
        }}
      />
      {isEnd ? (
        <div className="step-body">
          <div className="step-type">
            {step.params?.status === 'error' ? '✕ end' : '✓ end'}
            {logMark}
          </div>
          <div className="step-id">{step.id}</div>
        </div>
      ) : (
        <div className="step-body">
          <div className="step-head">
            <span className="step-type">{step.type}</span>
            {logMark}
          </div>
          <div className="step-id">{step.id}</div>
          {sum && <div className="step-sum">{sum}</div>}
          {errors.length > 0 && <div className="step-err">{errors[0]}</div>}
        </div>
      )}
      {handles.map((h, i) => {
        const place = handlePlace(shape, h, i, handles.length);
        return (
          <Handle key={h} id={h} type="source" position={place.position} style={{ ...place.style, background: EDGE_STYLE[h].color }} title={h} />
        );
      })}
      {(handles.length > 1 || shape === 'diamond') &&
        handles.map((h, i) => (
          <span key={h} className="handle-label" style={{ ...handlePlace(shape, h, i, handles.length).label, color: EDGE_STYLE[h].color }}>
            {EDGE_STYLE[h].label || 'next'}
          </span>
        ))}
    </div>
  );
}
