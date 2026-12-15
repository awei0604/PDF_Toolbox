import type { EditorTool } from "../store/useEditorStore";

export interface EditorShortcutAction {
  id: string;
  label: string;
  shortcutDisplay: string;
  match: (e: KeyboardEvent) => boolean;
}

export const EDITOR_SHORTCUTS = {
  select: { label: "選取工具", shortcut: "V" },
  text: { label: "新增文字", shortcut: "T" },
  image: { label: "插入圖片", shortcut: "I" },
  rect: { label: "矩形", shortcut: "R" },
  line: { label: "直線", shortcut: "L" },
  ellipse: { label: "橢圓", shortcut: "O" },
  annotation: { label: "新增註解", shortcut: "A" },
  undo: { label: "復原", shortcut: "Ctrl + Z" },
  redo: { label: "重做", shortcut: "Ctrl + Y" },
  copy: { label: "複製", shortcut: "Ctrl + C" },
  paste: { label: "貼上", shortcut: "Ctrl + V" },
  delete: { label: "刪除選取物件", shortcut: "Delete" },
  saveAs: { label: "另存新檔", shortcut: "Ctrl + S" },
  zoomIn: { label: "放大", shortcut: "Ctrl + +" },
  zoomOut: { label: "縮小", shortcut: "Ctrl + -" },
} as const;

export function isEditableInputTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
    return true;
  }
  return target.isContentEditable;
}

export interface ShortcutHandlers {
  onSelectTool: (tool: EditorTool) => void;
  onUndo: () => void;
  onRedo: () => void;
  onCopy: () => void;
  onPaste: () => void;
  onDelete: () => void;
  onSaveAs: () => void;
  onZoomIn: () => void;
  onZoomOut: () => void;
  onEscape: () => void;
}

/**
 * Centralized keyboard shortcut dispatcher for the PDF Editor.
 * Ignores shortcuts when focus is inside text inputs/textareas/selects so normal typing is never disrupted.
 */
export function handleEditorKeyDown(e: KeyboardEvent, handlers: ShortcutHandlers): void {
  if (isEditableInputTarget(e.target)) {
    if (e.key === "Escape") {
      (e.target as HTMLElement).blur();
    }
    return;
  }

  const ctrl = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();

  if (ctrl && !e.altKey) {
    if (key === "z" && !e.shiftKey) {
      e.preventDefault();
      handlers.onUndo();
      return;
    }
    if (key === "y" || (key === "z" && e.shiftKey)) {
      e.preventDefault();
      handlers.onRedo();
      return;
    }
    if (key === "c") {
      e.preventDefault();
      handlers.onCopy();
      return;
    }
    if (key === "v") {
      e.preventDefault();
      handlers.onPaste();
      return;
    }
    if (key === "s") {
      e.preventDefault();
      handlers.onSaveAs();
      return;
    }
    if (key === "=" || key === "+") {
      e.preventDefault();
      handlers.onZoomIn();
      return;
    }
    if (key === "-") {
      e.preventDefault();
      handlers.onZoomOut();
      return;
    }
    return;
  }

  if (e.altKey || e.shiftKey) return;

  switch (key) {
    case "v":
      e.preventDefault();
      handlers.onSelectTool("select");
      break;
    case "t":
      e.preventDefault();
      handlers.onSelectTool("text");
      break;
    case "i":
      e.preventDefault();
      handlers.onSelectTool("image");
      break;
    case "r":
      e.preventDefault();
      handlers.onSelectTool("rect");
      break;
    case "l":
      e.preventDefault();
      handlers.onSelectTool("line");
      break;
    case "o":
      e.preventDefault();
      handlers.onSelectTool("ellipse");
      break;
    case "a":
      e.preventDefault();
      handlers.onSelectTool("annotation");
      break;
    case "delete":
    case "backspace":
      e.preventDefault();
      handlers.onDelete();
      break;
    case "escape":
      e.preventDefault();
      handlers.onEscape();
      break;
  }
}
