import type { MenuItem } from "./components/ContextMenu";
import type { InputEditCommand } from "./editKeys";
import { t } from "./i18n";

/**
 * 输入框 / 文本域的右键菜单项。
 *
 * 浏览器菜单已经在宿主侧（Electron 主进程）关掉，原生输入框的「剪切/复制/粘贴」
 * 也就一起没了，这里用应用自己的菜单补回来。
 */

/** React 受控组件必须走原生 setter + input 事件，才能把值同步回 state。 */
function setFieldValue(
  field: HTMLInputElement | HTMLTextAreaElement,
  next: string,
) {
  const proto =
    field instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  setter?.call(field, next);
  field.dispatchEvent(new Event("input", { bubbles: true }));
}

function selectionOf(field: HTMLInputElement | HTMLTextAreaElement) {
  const start = field.selectionStart ?? 0;
  const end = field.selectionEnd ?? 0;
  return { start, end, selected: field.value.slice(start, end) };
}

async function writeClipboard(text: string) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    const area = document.createElement("textarea");
    area.value = text;
    document.body.appendChild(area);
    area.select();
    document.execCommand("copy");
    area.remove();
  }
}

export function isTextField(
  target: EventTarget | null,
): target is HTMLInputElement | HTMLTextAreaElement {
  if (!(target instanceof HTMLElement)) return false;
  if (target instanceof HTMLTextAreaElement) {
    return !target.disabled && !target.readOnly;
  }
  if (!(target instanceof HTMLInputElement)) return false;
  // 这些类型的 input 没有文本编辑语义，给了菜单也没用。
  const nonText = new Set([
    "checkbox",
    "radio",
    "button",
    "submit",
    "reset",
    "file",
    "range",
    "color",
    "image",
  ]);
  return !target.disabled && !target.readOnly && !nonText.has(target.type);
}

/**
 * 对输入框执行一次编辑命令：右键菜单与 macOS 的 ⌘ 编辑键共用。
 *
 * macOS 的系统菜单不注册编辑加速键，输入框里的 ⌘Z / ⌘X / ⌘C / ⌘V / ⌘A
 * 没有原生 Edit 菜单可依赖，由 App 的按键监听调到这里。
 * 撤销 / 重做走控件自己的编辑栈（execCommand 会触发 input 事件，
 * React 受控组件照常同步）；其余与右键菜单同一套实现。
 */
export function runTextFieldCommand(
  field: HTMLInputElement | HTMLTextAreaElement,
  command: InputEditCommand,
): void {
  const { start, end, selected } = selectionOf(field);
  switch (command) {
    case "undo":
      document.execCommand("undo");
      return;
    case "redo":
      document.execCommand("redo");
      return;
    case "cut":
      if (!selected) return;
      void writeClipboard(selected).then(() => {
        setFieldValue(
          field,
          field.value.slice(0, start) + field.value.slice(end),
        );
        field.setSelectionRange(start, start);
      });
      return;
    case "copy":
      if (selected) void writeClipboard(selected);
      return;
    case "paste":
      void navigator.clipboard
        .readText()
        .then((text) => {
          if (!text) return;
          setFieldValue(
            field,
            field.value.slice(0, start) + text + field.value.slice(end),
          );
          field.setSelectionRange(start + text.length, start + text.length);
        })
        .catch(() => {
          /* 剪贴板不可用时静默。 */
        });
      return;
    case "selectAll":
      field.focus();
      field.select();
      return;
  }
}

export function textFieldMenuItems(
  field: HTMLInputElement | HTMLTextAreaElement,
): MenuItem[] {
  const { start, end } = selectionOf(field);
  const hasSelection = start !== end;

  return [
    {
      label: t("剪切"),
      disabled: !hasSelection,
      onClick: () => runTextFieldCommand(field, "cut"),
    },
    {
      label: t("复制"),
      disabled: !hasSelection,
      onClick: () => runTextFieldCommand(field, "copy"),
    },
    {
      label: t("粘贴"),
      onClick: () => runTextFieldCommand(field, "paste"),
    },
    { separator: true },
    {
      label: t("全选"),
      onClick: () => runTextFieldCommand(field, "selectAll"),
    },
  ];
}