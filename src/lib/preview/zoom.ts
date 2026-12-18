const ZOOM_STEPS = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4];

export const ZOOM_MIN = ZOOM_STEPS[0];
export const ZOOM_MAX = ZOOM_STEPS[ZOOM_STEPS.length - 1];

/// 1 代表「適合寬度」，放大縮小以固定級距跳動
export function stepZoom(current: number, direction: 1 | -1): number {
  if (direction > 0) return ZOOM_STEPS.find((step) => step > current + 0.001) ?? ZOOM_MAX;
  return [...ZOOM_STEPS].reverse().find((step) => step < current - 0.001) ?? ZOOM_MIN;
}

/// Ctrl/⌘ + 滾輪縮放；回傳 true 表示已處理
export function handleZoomWheel(event: WheelEvent, current: number, apply: (zoom: number) => void) {
  if (!event.ctrlKey && !event.metaKey) return false;
  event.preventDefault();
  apply(stepZoom(current, event.deltaY < 0 ? 1 : -1));
  return true;
}
