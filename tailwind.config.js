/** @type {import('tailwindcss').Config} */
export default {
  darkMode: "class",
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  theme: {
    extend: {
      colors: {
        background: "oklch(100% 0 0)",
        foreground: "oklch(14.5% 0 0)",
        card: "oklch(100% 0 0)",
        sidebar: "oklch(96.9% 0 0)",
        primary: "oklch(20.5% 0 0)",
        "primary-foreground": "oklch(98.5% 0 0)",
        secondary: "oklch(96.9% 0 0)",
        "secondary-foreground": "oklch(20.5% 0 0)",
        muted: "oklch(96.9% 0 0)",
        "muted-foreground": "oklch(55.6% 0 0)",
        accent: "oklch(95% 0 0)",
        "accent-foreground": "oklch(20.5% 0 0)",
        border: "oklch(87.5% 0 0)",
        input: "oklch(87.5% 0 0)",
        ring: "oklch(70.8% 0 0)",
        ok: "oklch(72.3% 0.219 149.579)",
        warn: "oklch(82.8% 0.189 84.429)",
        err: "oklch(63.7% 0.237 25.331)",
      },
      borderRadius: {
        sm: "8px",
        md: "10px",
        lg: "12px",
        xl: "16px",
        "2xl": "20px",
        full: "9999px",
      },
    },
  },
  plugins: [],
}
