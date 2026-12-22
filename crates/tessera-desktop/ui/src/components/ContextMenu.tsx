import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

export type MenuItem = {
  label?: string;
  onClick?: () => void;
  disabled?: boolean;
  danger?: boolean;
  separator?: boolean;
  /**
   * 稳定动作 id。macOS 的原生菜单由主进程按模型重建，点击只回传 id，
   * 渲染层靠它找回 onClick；HTML 菜单不读这个字段。
   */
  action?: string;
  /**
   * 子菜单项。有值时这一行变成可展开的父项，鼠标悬停后向右展开，
   * 右边界放不下时自动翻到左侧。
   *
   * 用来把「同一动作的几种变体」收进一层，避免右键菜单拉得老长——
   * 例如「转储 SQL 文件」下的「仅结构 / 结构及数据」。
   */
  children?: MenuItem[];
};

type Props = {
  x: number;
  y: number;
  items: MenuItem[];
  onClose: () => void;
};

/** 子菜单相对父项的横向偏移：留一点重叠，鼠标移过去不会断开悬停。 */
const SUBMENU_OVERLAP = 4;

/**
 * 一个菜单面板。
 *
 * 子菜单是**同一组件的递归实例**，但以 `position: fixed` 渲染在父面板
 * 的 DOM 内部——这样根面板的 `contains()` 检查天然覆盖整棵菜单树，
 * 点进子菜单不会被当成「点到了外面」。
 *
 * `anchor` 为空表示根菜单（按 `x / y` 定位）；有值时按父项的行矩形
 * 决定展开方向。
 */
function MenuPanel({
  x,
  y,
  items,
  anchor,
  onClose,
  onSelect,
}: {
  x: number;
  y: number;
  items: MenuItem[];
  /** 父菜单项的矩形；为空表示这是根菜单。 */
  anchor: DOMRect | null;
  onClose: () => void;
  /** 点到叶子项时调用（先收起整棵菜单，再执行动作）。 */
  onSelect: (item: MenuItem) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ x, y });
  /** 量好尺寸再显示，否则会先在错误位置闪一帧。 */
  const [ready, setReady] = useState(anchor === null);
  /** 当前展开的子菜单所属行号。 */
  const [openIndex, setOpenIndex] = useState<number | null>(null);
  const [anchorRect, setAnchorRect] = useState<DOMRect | null>(null);

  useLayoutEffect(() => {
    const node = ref.current;
    if (!node) return;
    const rect = node.getBoundingClientRect();
    if (anchor === null) {
      // 根菜单：贴着鼠标，超出视口就往回推。
      setPosition({
        x: Math.max(4, Math.min(x, window.innerWidth - rect.width - 6)),
        y: Math.max(4, Math.min(y, window.innerHeight - rect.height - 6)),
      });
      return;
    }
    // 子菜单：默认贴在父项右侧；放不下就翻到左侧。
    const right = anchor.right - SUBMENU_OVERLAP;
    const left = anchor.left - rect.width + SUBMENU_OVERLAP;
    const fitsRight = right + rect.width <= window.innerWidth - 6;
    const nextX = fitsRight ? right : Math.max(4, left);
    const nextY = Math.max(
      4,
      Math.min(anchor.top - SUBMENU_OVERLAP, window.innerHeight - rect.height - 6),
    );
    setPosition({ x: nextX, y: nextY });
    setReady(true);
  }, [x, y, anchor]);

  /** 悬停某一行：有子菜单就展开，没有就收起已展开的。 */
  const hover = (index: number, item: MenuItem, event: React.MouseEvent) => {
    if (item.disabled || !item.children?.length) {
      setOpenIndex(null);
      return;
    }
    setOpenIndex(index);
    setAnchorRect(event.currentTarget.getBoundingClientRect());
  };

  return (
    <div
      ref={ref}
      className="context-menu"
      style={{
        left: position.x,
        top: position.y,
        // 根菜单由 useLayoutEffect 定位；子菜单量好尺寸前先藏起来。
        visibility: ready || anchor === null ? "visible" : "hidden",
      }}
      onContextMenu={(event) => event.preventDefault()}
    >
      {items.map((item, index) =>
        item.separator ? (
          <div className="context-sep" key={`sep-${index}`} />
        ) : (
          <button
            key={`${item.label}-${index}`}
            className={[
              "context-item",
              item.danger ? "danger" : "",
              item.children?.length ? "has-children" : "",
              openIndex === index ? "open" : "",
            ]
              .filter(Boolean)
              .join(" ")}
            disabled={item.disabled}
            onMouseEnter={(event) => hover(index, item, event)}
            onClick={() => {
              if (item.disabled) return;
              // 父项只负责展开，不触发动作——否则会连带执行子项里的第一项。
              if (item.children?.length) return;
              onSelect(item);
            }}
          >
            <span className="context-item-label">{item.label}</span>
            {item.children?.length ? (
              <span className="context-item-arrow" aria-hidden="true">
                ›
              </span>
            ) : null}
          </button>
        ),
      )}

      {openIndex !== null && items[openIndex]?.children?.length && anchorRect ? (
        <MenuPanel
          x={0}
          y={0}
          items={items[openIndex].children!}
          anchor={anchorRect}
          onClose={onClose}
          onSelect={onSelect}
        />
      ) : null}
    </div>
  );
}

export function ContextMenu({ x, y, items, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const close = (event: MouseEvent) => {
      if (ref.current && event.target instanceof Node && ref.current.contains(event.target)) {
        return;
      }
      onClose();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // 走捕获阶段并截断传播：App 的全局 Esc 是「取消正在执行的查询」，
      // 关一个右键菜单不应该把后台的查询也取消掉。
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("mousedown", close, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("mousedown", close, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);

  const select = (item: MenuItem) => {
    onClose();
    item.onClick?.();
  };

  return createPortal(
    <div ref={ref}>
      <MenuPanel
        x={x}
        y={y}
        items={items}
        anchor={null}
        onClose={onClose}
        onSelect={select}
      />
    </div>,
    document.body,
  );
}