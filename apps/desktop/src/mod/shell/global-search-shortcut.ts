//! Pure keyboard shortcut interception logic for Global Search (`Ctrl+K` / `Ctrl+F`).
//!
//! Why capture-phase for `Ctrl+F` on `live`?
//! Upstream `useConversationWorkspace` binds a bubble-phase `window` `keydown` listener
//! on `page === "live"` that focuses the legacy sidebar search input and expands the sidebar.
//! Intercepting `Ctrl+F` in the capture phase on `window` with `stopImmediatePropagation()`
//! cleanly suppresses the upstream bubble listener without modifying `useConversationWorkspace.ts`,
//! while keeping `Ctrl+K` in the bubble phase (honoring `event.defaultPrevented`) so
//! `ShortcutField`'s capture-phase shortcut recorder on the Settings page retains full priority.

import type { Page } from "../../app/app-types";

export interface ShortcutKeyboardEventLike {
  ctrlKey: boolean;
  metaKey: boolean;
  key: string;
  defaultPrevented: boolean;
  preventDefault: () => void;
  stopImmediatePropagation: () => void;
}

export function createGlobalSearchShortcutHandlers({
  getPage,
  onOpen,
  onToggle,
}: {
  getPage: () => Page;
  onOpen: () => void;
  onToggle: () => void;
}) {
  const onCaptureKeyDown = (event: ShortcutKeyboardEventLike) => {
    if (!(event.ctrlKey || event.metaKey)) return;
    if (getPage() !== "live") return;
    if (event.key.toLocaleLowerCase() !== "f") return;
    event.preventDefault();
    event.stopImmediatePropagation();
    onOpen();
  };

  const onBubbleKeyDown = (event: ShortcutKeyboardEventLike) => {
    if (event.defaultPrevented) return;
    if (!(event.ctrlKey || event.metaKey)) return;
    if (event.key.toLocaleLowerCase() !== "k") return;
    event.preventDefault();
    onToggle();
  };

  return { onCaptureKeyDown, onBubbleKeyDown };
}
