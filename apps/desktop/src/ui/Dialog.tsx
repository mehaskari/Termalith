import { type ReactNode, useEffect, useId, useRef } from "react";

interface Props {
  title: string;
  onCancel: () => void;
  children: ReactNode;
  /** Rendered in the footer, right-aligned. */
  actions: ReactNode;
  tone?: "default" | "warning";
  /** Extra class on the <dialog>, e.g. for a wider layout. */
  className?: string;
}

/**
 * Modal built on <dialog>: focus trapping and Esc handling come from the
 * browser. Focus starts on the control marked `data-autofocus` (React's
 * autoFocus runs while the dialog is still closed, so it has no effect),
 * else on the first control, and returns to where it was on closing.
 */
export function Dialog({ title, onCancel, children, actions, tone = "default", className }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const opener = useRef<Element | null>(null);
  const titleId = useId();

  useEffect(() => {
    const d = ref.current;
    if (d && !d.open) {
      opener.current ??= document.activeElement;
      d.showModal();
      d.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    }
    return () => {
      // Only when closing left the focus nowhere: a new dialog or a terminal
      // that took it keeps it.
      const back = opener.current;
      const lost = !document.activeElement || document.activeElement === document.body;
      if (lost && back instanceof HTMLElement && back.isConnected) back.focus();
    };
  }, []);

  return (
    <dialog
      ref={ref}
      className={`dialog dialog-${tone}${className ? ` ${className}` : ""}`}
      aria-labelledby={titleId}
      onCancel={(e) => {
        // React also reports the cancel of a dialog opened inside this one:
        // Esc closes only the one in front.
        if (e.target !== e.currentTarget) return;
        e.preventDefault();
        onCancel();
      }}
    >
      <h2 id={titleId}>{title}</h2>
      <div className="dialog-body">{children}</div>
      <div className="dialog-actions">{actions}</div>
    </dialog>
  );
}
