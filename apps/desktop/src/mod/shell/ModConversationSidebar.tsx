import { memo, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { MessageSquare, MessageSquarePlus, PanelLeftClose, Search, Trash2 } from "lucide-react";

import { useAnimatedPresence } from "../../shared/hooks/use-animated-presence";
import { ConfirmDialog } from "../../app/components/ConfirmDialog";
import type { ConversationIcon, ConversationSummary } from "../../conversations/conversations";
import {
  DEFAULT_CONVERSATION_SIDEBAR_WIDTH,
  MAX_CONVERSATION_SIDEBAR_WIDTH,
  MIN_CONVERSATION_SIDEBAR_WIDTH,
  normalizeConversationSidebarWidth,
} from "../../conversations/conversation-sidebar-width";
import { CollapsedConversationSidebar } from "../../conversations/CollapsedConversationSidebar";
import {
  ConversationActionsPopover,
  conversationActionsPosition,
  type ConversationActionsPosition,
} from "../../conversations/ConversationActionsPopover";
import { ConversationRow } from "../../conversations/ConversationSidebarItems";
import { useConversationSidebarResize } from "../../conversations/useConversationSidebarResize";
import { groupConversationsByTime } from "../conversations/time-groups";

type ModSidebarProps = {
  open: boolean;
  conversations: ConversationSummary[];
  activeId?: string;
  selectedId?: string;
  width: number;
  onPreviewWidth?: (width: number) => void;
  onWidthChange: (width: number) => void;
  onResizeStateChange: (resizing: boolean) => void;
  onToggle: () => void;
  onNew: () => void;
  onSelect: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onIconChange: (id: string, icon: ConversationIcon | null) => void;
  onResetCustomization: (id: string) => void;
  onDelete: (id: string) => Promise<void>;
  onGenerateTitle: (id: string, regenerate: boolean) => Promise<void>;
  titleConfigured: boolean;
  onOpenTitleSettings: () => void;
  onOpenGlobalSearch: () => void;
};

export const ModConversationSidebar = memo(function ModConversationSidebar({
  open,
  conversations,
  activeId,
  selectedId,
  width,
  onPreviewWidth,
  onWidthChange,
  onResizeStateChange,
  onToggle,
  onNew,
  onSelect,
  onRename,
  onIconChange,
  onResetCustomization,
  onDelete,
  onGenerateTitle,
  titleConfigured,
  onOpenTitleSettings,
  onOpenGlobalSearch,
}: ModSidebarProps) {
  const { t } = useTranslation();
  const timeGroups = useMemo(
    () => groupConversationsByTime(conversations, activeId),
    [activeId, conversations],
  );
  const [actionsId, setActionsId] = useState<string | null>(null);
  const [actionsPopoverPosition, setActionsPopoverPosition] = useState<ConversationActionsPosition | null>(null);
  const [choosingIcon, setChoosingIcon] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editDraft, setEditDraft] = useState("");
  const [pendingDelete, setPendingDelete] = useState<ConversationSummary | null>(null);
  const [deleting, setDeleting] = useState(false);
  const actionsTriggerRef = useRef<HTMLButtonElement>(null);

  const closeActions = (restoreFocus = false) => {
    setActionsId(null);
    setChoosingIcon(false);
    if (restoreFocus) window.requestAnimationFrame(() => actionsTriggerRef.current?.focus());
  };

  const resize = useConversationSidebarResize({
    width,
    onPreviewWidth,
    onWidthChange,
    onResizeStateChange,
    onBeforeStart: () => closeActions(),
  });

  const handleToggle = () => {
    if (resize.resizing) resize.finish();
    closeActions();
    setEditingId(null);
    onToggle();
  };

  const selectConversation = (id: string) => {
    closeActions();
    onSelect(id);
  };

  const openActions = (
    conversation: ConversationSummary,
    target: HTMLButtonElement,
    clientX: number,
    clientY: number,
  ) => {
    actionsTriggerRef.current = target;
    setActionsPopoverPosition(conversationActionsPosition(clientX, clientY));
    setChoosingIcon(false);
    setActionsId(conversation.id);
  };

  const startRename = (conversation: ConversationSummary) => {
    setEditDraft(conversation.title);
    setEditingId(conversation.id);
    closeActions();
  };

  const menuConversation = conversations.find((conversation) => conversation.id === actionsId);
  const actionsPresence = useAnimatedPresence(
    menuConversation && actionsPopoverPosition
      ? { conversation: menuConversation, position: actionsPopoverPosition, choosingIcon }
      : null,
    120,
  );

  const confirmDelete = async () => {
    if (!pendingDelete || deleting) return;
    setDeleting(true);
    try {
      await onDelete(pendingDelete.id);
    } finally {
      setDeleting(false);
      setPendingDelete(null);
    }
  };

  return (
    <aside
      className={[
        "conversation-sidebar",
        open ? "" : "conversation-sidebar-collapsed",
        resize.resizing ? "conversation-sidebar-resizing" : "",
      ].filter(Boolean).join(" ")}
      aria-label={t("conversations.sidebar")}
    >
      {!open ? (
        <CollapsedConversationSidebar
          conversations={conversations}
          activeId={activeId}
          selectedId={selectedId}
          onToggle={handleToggle}
          onNew={onNew}
          onSelect={onSelect}
          onSearch={onOpenGlobalSearch}
        />
      ) : <>
      <div
        className="conversation-sidebar-resize-handle"
        role="separator"
        aria-label={t("conversations.sidebar")}
        aria-orientation="vertical"
        aria-valuemin={MIN_CONVERSATION_SIDEBAR_WIDTH}
        aria-valuemax={MAX_CONVERSATION_SIDEBAR_WIDTH}
        aria-valuenow={width}
        aria-valuetext={`${width}px`}
        tabIndex={0}
        onPointerDown={resize.start}
        onPointerMove={resize.resize}
        onPointerUp={resize.stop}
        onPointerCancel={resize.stop}
        onLostPointerCapture={resize.finish}
        onDoubleClick={() => onWidthChange(normalizeConversationSidebarWidth(
          DEFAULT_CONVERSATION_SIDEBAR_WIDTH,
        ))}
        onKeyDown={resize.resizeWithKeyboard}
      />
      <div className="conversation-sidebar-header">
        <span className="conversation-sidebar-brand">VRCS</span>
        <div className="conversation-sidebar-header-actions">
          <button
            className="sidebar-icon-button"
            type="button"
            aria-label={t("globalSearch.openTooltip")}
            data-tooltip={t("globalSearch.openTooltip")}
            onClick={onOpenGlobalSearch}
          >
            <Search size={18} />
          </button>
          <button
            className="sidebar-icon-button"
            type="button"
            aria-label={t("conversations.collapseSidebar")}
            data-tooltip={t("conversations.collapseSidebar")}
            aria-expanded="true"
            onClick={handleToggle}
          >
            <PanelLeftClose size={18} />
          </button>
        </div>
      </div>
      <button className="new-conversation-button" type="button" onClick={onNew}>
        <MessageSquarePlus size={17} />
        <span>{t("conversations.startNew")}</span>
      </button>
      <div className="conversation-sidebar-list" onScroll={() => closeActions()}>
        {timeGroups.length > 0 ? timeGroups.map((group) => (
          <section
            key={group.key}
            className="conversation-group"
            aria-labelledby={`conversation-group-${group.key}`}
          >
            <h2 id={`conversation-group-${group.key}`}>
              {t(`conversations.timeGroups.${group.key}`)}
            </h2>
            {group.items.map((conversation) => (
              <ConversationRow
                key={conversation.id}
                conversation={conversation}
                active={conversation.id === activeId}
                selected={selectedId === conversation.id}
                editing={editingId === conversation.id}
                editDraft={editDraft}
                actionsOpen={actionsId === conversation.id}
                onDraftChange={setEditDraft}
                onCommitRename={() => {
                  onRename(conversation.id, editDraft);
                  setEditingId(null);
                }}
                onCancelRename={() => setEditingId(null)}
                onSelect={selectConversation}
                onOpenActions={openActions}
              />
            ))}
          </section>
        )) : (
          <div className="conversation-list-empty">
            <MessageSquare size={15} aria-hidden="true" />
            <span>{t("conversations.empty")}</span>
          </div>
        )}
      </div>
      {actionsPresence.mounted && actionsPresence.value && (
        <ConversationActionsPopover
          conversation={actionsPresence.value.conversation}
          position={actionsPresence.value.position}
          closing={actionsPresence.closing}
          choosingIcon={actionsPresence.value.choosingIcon}
          onChooseIcon={(icon) => {
            onIconChange(actionsPresence.value!.conversation.id, icon);
            closeActions();
          }}
          onStartRename={() => startRename(actionsPresence.value!.conversation)}
          onShowIconPicker={() => setChoosingIcon(true)}
          onResetCustomization={() => {
            onResetCustomization(actionsPresence.value!.conversation.id);
            closeActions();
          }}
          titleConfigured={titleConfigured}
          onGenerateTitle={() => {
            void onGenerateTitle(actionsPresence.value!.conversation.id, Boolean(actionsPresence.value!.conversation.summaryTitle));
            closeActions();
          }}
          onOpenTitleSettings={() => {
            closeActions();
            onOpenTitleSettings();
          }}
          onDelete={() => {
            const target = actionsPresence.value!.conversation;
            closeActions();
            setPendingDelete(target);
          }}
          onClose={closeActions}
        />
      )}
      <ConfirmDialog
        open={Boolean(pendingDelete)}
        title={t("conversations.delete")}
        message={t("conversations.deleteConfirm", { title: pendingDelete?.title ?? "" })}
        confirmLabel={t("conversations.delete")}
        busy={deleting}
        icon={<Trash2 size={16} />}
        returnFocusRef={actionsTriggerRef}
        onClose={() => setPendingDelete(null)}
        onConfirm={confirmDelete}
      />
      </>}
    </aside>
  );
});
