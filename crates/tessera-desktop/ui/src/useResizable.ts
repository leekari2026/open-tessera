import { useCallback, useEffect, useRef, useState } from "react";

/**
 * 可拖拽面板宽度，带上下限并持久化到 localStorage。
 *
 * `edge` 决定拖拽手柄在哪一侧：面板在左侧时手柄在右缘（"right"），
 * 面板在右侧时手柄在左缘（"left"），拖拽方向相反。
 */
export function useResizableWidth(
  storageKey: string,
  fallback: number,
  min: number,
  max: number,
  edge: "left" | "right" = "right",
) {
  const [width, setWidth] = useState<number>(() => {
    const saved = Number(localStorage.getItem(storageKey));
    if (Number.isFinite(saved) && saved >= min && saved <= max) return saved;
    return fallback;
  });
  const widthRef = useRef(width);
  widthRef.current = width;

  useEffect(() => {
    localStorage.setItem(storageKey, String(width));
  }, [storageKey, width]);

  /** 窗口变窄时把宽度收敛回可视范围，避免面板吃光主区。 */
  useEffect(() => {
    const onResize = () => {
      const limit = Math.min(max, Math.max(min, window.innerWidth * 0.45));
      if (widthRef.current > limit) setWidth(limit);
    };
    window.addEventListener("resize", onResize);
    onResize();
    return () => window.removeEventListener("resize", onResize);
  }, [min, max]);

  const startResize = useCallback(
    (event: React.MouseEvent) => {
      event.preventDefault();
      const startX = event.clientX;
      const startWidth = widthRef.current;
      const direction = edge === "right" ? 1 : -1;
      const onMove = (moveEvent: MouseEvent) => {
        const delta = (moveEvent.clientX - startX) * direction;
        setWidth(Math.max(min, Math.min(max, startWidth + delta)));
      };
      const onUp = () => {
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        document.body.style.cursor = "";
        document.body.style.userSelect = "";
      };
      document.body.style.cursor = "col-resize";
      document.body.style.userSelect = "none";
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [edge, min, max],
  );

  return { width, startResize };
}

/** 窄窗口断点：供面板自动收起等响应式行为使用。 */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() =>
    typeof window === "undefined" ? false : window.matchMedia(query).matches,
  );

  useEffect(() => {
    const list = window.matchMedia(query);
    const onChange = () => setMatches(list.matches);
    onChange();
    list.addEventListener("change", onChange);
    return () => list.removeEventListener("change", onChange);
  }, [query]);

  return matches;
}
