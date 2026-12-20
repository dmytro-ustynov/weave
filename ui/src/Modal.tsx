import { useEffect, type ReactNode } from 'react';

export interface ModalButton {
  label: string;
  kind?: 'primary' | 'danger';
  onClick: () => void;
}

/** A small blocking dialog with a message and a row of buttons. Escape picks the last button. */
export function Modal({ title, children, buttons }: { title: string; children?: ReactNode; buttons: ModalButton[] }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') buttons[buttons.length - 1]?.onClick();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [buttons]);
  return (
    <div className="modal-back">
      <div className="modal confirm" role="dialog" aria-label={title}>
        <h3>{title}</h3>
        {children && <div className="modal-body">{children}</div>}
        <div className="modal-buttons">
          {buttons.map((b, i) => (
            <button key={b.label} className={b.kind ?? ''} autoFocus={i === 0} onClick={b.onClick}>
              {b.label}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
