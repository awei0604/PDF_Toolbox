interface UploadDropzoneProps {
  title: string;
  hint?: string;
  isDragging: boolean;
  loading?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

export default function UploadDropzone({
  title,
  hint,
  isDragging,
  loading = false,
  disabled = false,
  onSelect,
}: UploadDropzoneProps) {
  return (
    <button
      type="button"
      className={`dropzone ${isDragging ? "dragging" : ""}`}
      onClick={onSelect}
      disabled={disabled || loading}
    >
      <svg
        className="dropzone-icon"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="square"
        strokeLinejoin="miter"
        aria-hidden="true"
      >
        <path d="M12 15.5V4.5M12 4.5L7.75 8.75M12 4.5L16.25 8.75M4 16.5V19.5H20V16.5" />
      </svg>
      <div className="dropzone-text">
        <div className="dropzone-title">{loading ? "讀取檔案中..." : title}</div>
        {hint && <div className="dropzone-hint">{hint}</div>}
      </div>
    </button>
  );
}
