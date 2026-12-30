import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Hexagon, Zap } from "lucide-react";
import {
  availableMonitors,
  currentMonitor,
  getCurrentWindow,
  LogicalPosition,
  primaryMonitor,
  type Monitor,
} from "@tauri-apps/api/window";
import { useAppearance } from "../appearance";
import {
  getRunningCount,
  isTauriRuntime,
  setOrbVisible,
  subscribeSnapshotUpdates,
  toggleOrbPopover,
} from "../api";
import "./DesktopOrb.css";

const POSITION_KEY = "agent-hub:orb-position";
type Point = { x: number; y: number };
type SavedPosition = Point & { monitor?: string };

function readPosition(): SavedPosition | null {
  try {
    const p = JSON.parse(localStorage.getItem(POSITION_KEY) ?? "null");
    return Number.isFinite(p?.x) && Number.isFinite(p?.y) ? p : null;
  } catch {
    return null;
  }
}

function matchesDisplay(monitor: Monitor, p: SavedPosition) {
  // Windows uses a shared physical desktop. Dividing each display's origin
  // by its own DPI can produce overlapping logical rectangles.
  if (p.monitor) return monitor.name === p.monitor;
  // Keep the original global logical coordinates on macOS.
  const origin = monitor.position.toLogical(monitor.scaleFactor);
  const size = monitor.size.toLogical(monitor.scaleFactor);
  return p.x >= origin.x && p.y >= origin.y &&
    p.x < origin.x + size.width && p.y < origin.y + size.height;
}

async function placeOrb(restore: boolean, cancelled: () => boolean) {
  const orb = getCurrentWindow();
  const saved = restore ? readPosition() : null;
  const display = restore
    ? saved && (await availableMonitors()).find((m) => matchesDisplay(m, saved))
    : await currentMonitor();
  const monitor = display || await primaryMonitor();
  if (!monitor || cancelled()) return;

  const scale = await orb.scaleFactor();
  const size = (await orb.outerSize()).toLogical(scale);
  const position = await orb.outerPosition();
  const current = position.toLogical(scale);
  const origin = monitor.workArea.position.toLogical(monitor.scaleFactor);
  const area = monitor.workArea.size.toLogical(monitor.scaleFactor);
  const right = origin.x + area.width - size.width;
  const bottom = origin.y + area.height - size.height;
  // Keep the entire button clickable after dragging past an edge, changing
  // resolution or disconnecting a display. Start near the bottom right.
  const windows = navigator.platform.startsWith("Win");
  const restored = saved?.monitor ? { x: origin.x + saved.x, y: origin.y + saved.y } : saved;
  const p = display && (restore ? restored : current);
  const x = Math.max(origin.x, Math.min(right, p?.x ?? right - 18));
  const y = Math.max(origin.y, Math.min(bottom, p?.y ?? bottom - 36));
  if (cancelled()) return;
  const target = new LogicalPosition(x, y);
  if (windows) {
    // The hidden window may still use the previous screen's DPI.
    const physical = target.toPhysical(monitor.scaleFactor).round();
    if (position.x !== physical.x || position.y !== physical.y) await orb.setPosition(physical);
  } else if (current.x !== x || current.y !== y) {
    await orb.setPosition(target);
  }
  if (!restore && !cancelled()) {
    const next = windows && monitor.name
      ? { monitor: monitor.name, x: x - origin.x, y: y - origin.y }
      : { x, y };
    localStorage.setItem(POSITION_KEY, JSON.stringify(next));
  }
}

function useOrbWindow() {
  const { appearance, update } = useAppearance();
  const visible = appearance.orbVisible;
  // Keep the latest theme when closing, without re-placing the orb on a theme change.
  const updateAppearance = useRef(update);
  useLayoutEffect(() => { updateAppearance.current = update; }, [update]);

  useLayoutEffect(() => {
    document.documentElement.classList.add("orb-window");
    return () => document.documentElement.classList.remove("orb-window");
  }, []);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const orb = getCurrentWindow();
    if (!visible) {
      void setOrbVisible(false).catch(console.error);
      return;
    }

    let disposed = false;
    let timer: number | undefined;
    const listeners: Array<() => void> = [];
    // Native dragging may consume pointerup. Debounce actual window movement
    // instead of relying on the webview to receive the end of every drag.
    function schedulePlacement() {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        void placeOrb(false, () => disposed).catch(console.error);
      }, 250);
    }
    function register(stop: () => void) {
      if (disposed) stop();
      else listeners.push(stop);
    }
    async function show() {
      // Rust hides both windows immediately. Treat a system close like the
      // settings switch so every webview and the next launch agree.
      register(await orb.onCloseRequested((event) => {
        event.preventDefault();
        if (!disposed) updateAppearance.current({ orbVisible: false });
      }));
      if (disposed) return;
      await placeOrb(true, () => disposed).catch(console.error);
      if (disposed) return;
      await setOrbVisible(true);
      if (disposed) return;
      void orb.onMoved(schedulePlacement).then(register).catch(console.error);
      void orb.onScaleChanged(schedulePlacement).then(register).catch(console.error);
    }
    void show().catch(console.error);
    return () => {
      disposed = true;
      window.clearTimeout(timer);
      for (const stop of listeners) stop();
    };
  }, [visible]);
}

export function DesktopOrb() {
  useOrbWindow();
  const [count, setCount] = useState<number | null>(null);
  const press = useRef<Point | null>(null);

  useEffect(() => {
    let active = true;
    let received = false;
    const subscription = subscribeSnapshotUpdates((snapshot) => {
      received = true;
      if (active) setCount(snapshot.runningCount);
    });
    // Subscribe before reading the cache to avoid losing a startup update.
    void subscription.then(getRunningCount).then((initial) => {
      if (active && !received) setCount(initial);
    }).catch(console.error);
    return () => {
      active = false;
      void subscription.then((unlisten) => unlisten());
    };
  }, []);

  const running = count !== null && count > 0;
  const label = count === null ? "同步中" : running ? "运行中" : "空闲";
  const title = `Agent Hub · ${running ? count + " 个会话" : ""}${label} · 单击展开，拖动移动`;

  return (
    <button
      className="desktop-orb"
      type="button"
      title={title}
      aria-label={title}
      data-running={running}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        // Use local coordinates for the threshold. The orb has not moved yet,
        // so the test is independent of monitor origins and Retina scaling.
        press.current = { x: event.clientX, y: event.clientY };
        event.currentTarget.setPointerCapture(event.pointerId);
      }}
      onPointerMove={(event) => {
        const start = press.current;
        if (!start || !(event.buttons & 1)) return;
        if (Math.hypot(event.clientX - start.x, event.clientY - start.y) < 4) return;
        // Consume the press before handing control to the OS. A synthetic
        // click following a drag must never toggle the compact popover.
        press.current = null;
        if (isTauriRuntime()) void getCurrentWindow().startDragging().catch(console.error);
      }}
      onPointerCancel={() => { press.current = null; }}
      onLostPointerCapture={() => { press.current = null; }}
      onPointerUp={(event) => {
        const start = press.current;
        press.current = null;
        if (!start || event.button !== 0) return;
        // A fast gesture can reach pointerup without a single pointermove.
        if (Math.hypot(event.clientX - start.x, event.clientY - start.y) < 4) {
          void toggleOrbPopover().catch(console.error);
        }
      }}
      onClick={(event) => {
        // Keyboard and accessibility activations have no pointer sequence.
        if (event.detail === 0) void toggleOrbPopover().catch(console.error);
      }}
      onContextMenu={(event) => event.preventDefault()}
    >
      {running ? (
        <strong><Zap size={13} fill="currentColor" />{count > 99 ? "99+" : count}</strong>
      ) : (
        <span className="orb-mark"><Hexagon size={23} /></span>
      )}
      <span className="orb-caption">{label}</span>
    </button>
  );
}
