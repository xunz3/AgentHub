import colors from "tailwindcss/colors.js";

// Keep Tailwind's original dark-mode text shades as fallbacks. In light mode
// only foreground colors change, so progress bars and status dots stay vivid.
function textShades(name, shades) {
  return Object.fromEntries(shades.map((shade) => {
    const rgb = colors[name][shade].slice(1).match(/../g)
      .map((byte) => parseInt(byte, 16)).join(" ");
    const token = name === "slate" ? `slate-${shade}` : name;
    return [shade, `rgb(var(--text-${token}, ${rgb}) / <alpha-value>)`];
  }));
}

/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        canvas: "rgb(var(--surface-canvas) / <alpha-value>)",
        sidebar: "rgb(var(--surface-sidebar) / <alpha-value>)",
        chrome: "rgb(var(--surface-chrome) / <alpha-value>)",
        card: "rgb(var(--surface-card) / <alpha-value>)",
        elevated: "rgb(var(--surface-elevated) / <alpha-value>)",
        active: "rgb(var(--surface-active) / <alpha-value>)",
        "active-hover": "rgb(var(--surface-active-hover) / <alpha-value>)",
        danger: "rgb(var(--surface-danger) / <alpha-value>)",
        ink: "rgb(var(--ink) / <alpha-value>)",
      },
      textColor: {
        slate: textShades("slate", [100, 200, 300, 400, 500, 600]),
        ...Object.fromEntries(
          ["indigo", "cyan", "emerald", "rose", "amber", "violet", "teal", "sky"]
            .map((name) => [name, textShades(name, [100, 200, 300, 400])])
        ),
      },
      opacity: { 12: "0.12" },
      fontFamily: {
        sans: [
          "-apple-system",
          "BlinkMacSystemFont",
          "SF Pro Text",
          "Inter",
          "Segoe UI",
          "Roboto",
          "sans-serif",
        ],
        mono: [
          "SF Mono",
          "JetBrains Mono",
          "ui-monospace",
          "SFMono-Regular",
          "Menlo",
          "Monaco",
          "Consolas",
          "monospace",
        ],
      },
    },
  },
  plugins: [],
};
