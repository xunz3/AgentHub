import { createContext, useContext, useEffect, useLayoutEffect, useState } from "react";
import { setTheme } from "@tauri-apps/api/app";
import { emit, listen } from "@tauri-apps/api/event";
import { Moon, Sun } from "lucide-react";
import { isTauriRuntime } from "./api";

type Appearance = { theme: "dark" | "light"; orbVisible: boolean };
const STORAGE_KEY = "agent-hub:appearance";
const EVENT = "appearance-changed";
const defaults: Appearance = { theme: "dark", orbVisible: true };

function readAppearance(): Appearance {
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null");
    return {
      theme: saved?.theme === "light" ? "light" : "dark",
      orbVisible: saved?.orbVisible !== false,
    };
  } catch {
    return defaults;
  }
}

const Context = createContext<{
  appearance: Appearance;
  update: (change: Partial<Appearance>) => void;
} | null>(null);

export function useAppearance() {
  const value = useContext(Context);
  if (!value) throw new Error("Missing AppearanceProvider");
  return value;
}

export function AppearanceProvider({ children }: { children: React.ReactNode }) {
  const [appearance, setAppearance] = useState(readAppearance);

  useLayoutEffect(() => {
    document.documentElement.dataset.theme = appearance.theme;
    // Set the native title bar once, from the dashboard only.
    if (isTauriRuntime() && !window.location.hash) {
      void setTheme(appearance.theme).catch(console.error);
    }
  }, [appearance.theme]);

  useEffect(() => {
    // Some webview engines do not forward storage events to hidden windows.
    // Native broadcasts also keep the orb and popover in sync in that case.
    if (isTauriRuntime()) {
      const subscription = listen<Appearance>(EVENT, ({ payload }) => setAppearance(payload));
      return () => { void subscription.then((unlisten) => unlisten()); };
    }
    const sync = (event: StorageEvent) => {
      if (event.key === STORAGE_KEY) setAppearance(readAppearance());
    };
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);

  function update(change: Partial<Appearance>) {
    const next = { ...appearance, ...change };
    setAppearance(next);
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    } catch (error) {
      console.warn("Appearance will only persist for this session", error);
    }
    if (isTauriRuntime()) void emit(EVENT, next).catch(console.error);
  }

  return <Context.Provider value={{ appearance, update }}>{children}</Context.Provider>;
}

export function AppearanceSettings() {
  const { appearance, update } = useAppearance();
  const showOrbOption = /^(Mac|Win)/.test(navigator.platform);
  return (
    <section className="divide-y divide-ink/[0.08] rounded-xl border border-ink/[0.08] bg-card px-5">
      <div className="flex items-center justify-between gap-4 py-4">
        <h3 className="text-sm font-semibold">外观主题</h3>
        <div role="group" aria-label="外观主题" className="flex gap-1 rounded-lg border border-ink/[0.08] bg-canvas p-1">
          {(["light", "dark"] as const).map((theme) => {
            const Icon = theme === "light" ? Sun : Moon;
            return (
              <button
                key={theme}
                type="button"
                aria-pressed={appearance.theme === theme}
                onClick={() => update({ theme })}
                className="flex items-center gap-1.5 rounded-md px-3 py-1.5 text-xs font-medium text-slate-400 hover:text-ink aria-pressed:bg-elevated aria-pressed:text-indigo-300 aria-pressed:shadow-sm"
              >
                <Icon size={14} />{theme === "light" ? "浅色" : "深色"}
              </button>
            );
          })}
        </div>
      </div>
      {showOrbOption && (
        <div className="flex items-center justify-between gap-4 py-4">
          <div>
            <h3 className="text-sm font-semibold">桌面圆盘</h3>
            <p className="mt-1 text-xs text-slate-400">
              置顶显示运行中的会话数。单击查看剩余额度和会话状态，拖动时面板跟随。
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-label="桌面圆盘"
            aria-checked={appearance.orbVisible}
            onClick={() => update({ orbVisible: !appearance.orbVisible })}
            className="flex h-6 w-11 shrink-0 items-center rounded-full bg-slate-500 px-1 transition-colors aria-checked:bg-indigo-500"
          >
            <span className={`h-4 w-4 rounded-full bg-white shadow-sm transition-transform ${appearance.orbVisible ? "translate-x-5" : ""}`} />
          </button>
        </div>
      )}
    </section>
  );
}
