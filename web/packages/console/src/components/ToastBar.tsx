export interface ToastMessage {
  id: number;
  tone: 'emerald' | 'rose' | 'amber';
  text: string;
}

export function ToastBar({
  toast,
  onDismiss,
}: {
  toast: ToastMessage | null;
  onDismiss: () => void;
}) {
  if (!toast) return null;
  return (
    <div className={`banner banner-${toast.tone}`} style={{ marginBottom: 18 }}>
      <div>{toast.text}</div>
      <button className="btn btn-sm" onClick={onDismiss} type="button">
        Dismiss
      </button>
    </div>
  );
}
