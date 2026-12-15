import { useState } from "react";
import type { Config, DeskTheme, DeskWidget, Patch, VariantId } from "./config";
import type { Texts } from "./i18n";

/** A widget as the presets write it: only what differs from the defaults. */
function w(kind: string, style: string, x: number, y: number, width: number, height: number, extra: Partial<DeskWidget> = {}): DeskWidget {
  return {
    kind, style, color: "primary", background: "glass", screen: 0, x, y, width, height,
    text: "", parts: [], font: "", tilt: 0, ...extra,
  };
}

type Preset = { id: string; variant: VariantId; theme: Omit<DeskTheme, "name"> };

/** Arrangements that ship with JAYU OS, named by `presetName`. Each one
 * also sets the shell's colour scheme variant, so the whole look changes. */
const PRESETS: Preset[] = [
  {
    id: "minimal", variant: "tonalSpot",
    theme: {
      arrange: "free", hoverEffect: "lift",
      widgets: [
        w("clock", "digital", 0.3, 0.25, 640, 250, { background: "none", font: "Segoe UI Variable Display" }),
        w("music", "pill", 0.38, 0.66, 420, 86),
      ],
    },
  },
  {
    id: "neon", variant: "vibrant",
    theme: {
      arrange: "free", hoverEffect: "glow",
      widgets: [
        w("clock", "stacked", 0.04, 0.06, 260, 330, { background: "none", font: "Impact", color: "tertiary" }),
        w("lyrics", "neon", 0.22, 0.42, 640, 110, { background: "none", font: "Impact", color: "tertiary" }),
        w("music", "wave", 0.22, 0.6, 440, 170, { color: "tertiary" }),
        w("system", "rings", 0.04, 0.66, 330, 150, { background: "solid", color: "secondary" }),
      ],
    },
  },
  {
    id: "editorial", variant: "expressive",
    theme: {
      arrange: "free", hoverEffect: "tile",
      widgets: [
        w("clock", "stacked", 0.04, 0.07, 300, 430, { background: "none", font: "Georgia", color: "secondary" }),
        w("music", "poster", 0.21, 0.07, 290, 400),
        w("calendar", "month", 0.38, 0.07, 300, 300, { background: "solid" }),
        w("notes", "paper", 0.38, 0.4, 300, 220, { color: "tertiary", font: "Georgia" }),
      ],
    },
  },
  {
    id: "zen", variant: "neutral",
    theme: {
      arrange: "categories", hoverEffect: "tile",
      widgets: [
        w("clock", "analog", 0.42, 0.22, 300, 300, { background: "none" }),
        w("lyrics", "wave", 0.31, 0.56, 700, 150, { background: "none", font: "Gabriola" }),
      ],
    },
  },
  {
    id: "retro", variant: "content",
    theme: {
      arrange: "free", hoverEffect: "lift",
      widgets: [
        w("clock", "digital", 0.04, 0.06, 400, 170, { font: "Consolas", color: "secondary" }),
        w("music", "vinyl", 0.04, 0.27, 520, 210),
        w("system", "bars", 0.04, 0.5, 340, 170, { font: "Consolas" }),
        w("notes", "paper", 0.23, 0.5, 300, 200, { font: "Segoe Print", color: "tertiary" }),
      ],
    },
  },
  {
    id: "cyber", variant: "fidelity",
    theme: {
      arrange: "categories", hoverEffect: "glow",
      widgets: [
        w("claude", "chart", 0.04, 0.06, 360, 220, { color: "tertiary", tilt: 22 }),
        w("system", "rings", 0.04, 0.3, 360, 160, { tilt: 22 }),
        w("clock", "digital", 0.04, 0.48, 360, 170, { font: "Cascadia Code", tilt: 22, background: "solid" }),
        w("music", "crystal", 0.04, 0.67, 380, 180, { color: "secondary", tilt: 22 }),
      ],
    },
  },
  {
    id: "studio", variant: "tonalSpot",
    theme: {
      arrange: "categories", hoverEffect: "tile",
      widgets: [
        w("clock", "stacked", 0.04, 0.06, 240, 270, { background: "none", font: "Bahnschrift" }),
        w("calendar", "month", 0.04, 0.42, 300, 300),
        w("notes", "paper", 0.2, 0.06, 320, 270, { color: "tertiary" }),
        w("system", "bars", 0.2, 0.42, 320, 160),
        w("music", "crystal", 0.2, 0.6, 360, 170),
      ],
    },
  },
];

function presetName(t: Texts, id: string): [string, string] {
  return ({
    minimal: [t.themeMinimal, t.themeMinimalHint],
    neon: [t.themeNeon, t.themeNeonHint],
    editorial: [t.themeEditorial, t.themeEditorialHint],
    zen: [t.themeZen, t.themeZenHint],
    retro: [t.themeRetro, t.themeRetroHint],
    cyber: [t.themeCyber, t.themeCyberHint],
    studio: [t.themeStudio, t.themeStudioHint],
  } as Record<string, [string, string]>)[id] ?? [id, ""];
}

/** The screen in miniature: each widget as a rounded block where it sits. */
function Preview({ widgets }: { widgets: DeskWidget[] }) {
  // A 16:9 screen of 1920×1080 logical pixels.
  return (
    <div className="theme-preview" aria-hidden="true">
      {widgets.map((widget, i) => (
        <span key={i} className={`theme-block theme-${widget.kind} role-${widget.color} bg-${widget.background}`} style={{
          left: `${widget.x * 100}%`, top: `${widget.y * 100}%`,
          width: `${(widget.width / 1920) * 100}%`, height: `${(widget.height / 1080) * 100}%`,
          transform: widget.tilt ? `perspective(160px) rotateY(${-widget.tilt}deg)` : undefined,
        }} />
      ))}
    </div>
  );
}

type Props = {
  t: Texts;
  config: Config;
  change: (patch: Patch<Config>) => void;
};

/** Desktop themes: arrangements of widgets to apply in one click, the
 * ones that ship and the user's own. */
export function DesktopThemes({ t, config, change }: Props) {
  const saved = config.desktop?.themes ?? [];
  const [name, setName] = useState("");
  const apply = (theme: Omit<DeskTheme, "name">, variant?: VariantId) =>
    change({
      desktop: { widgets: theme.widgets, arrange: theme.arrange, hoverEffect: theme.hoverEffect },
      ...(variant ? { theme: { variant } } : {}),
    });
  const saveCurrent = () => {
    const label = name.trim() || `${t.themeMine} ${saved.length + 1}`;
    const theme: DeskTheme = {
      name: label,
      widgets: config.desktop?.widgets ?? [],
      arrange: config.desktop?.arrange ?? "free",
      hoverEffect: config.desktop?.hoverEffect ?? "lift",
    };
    change({ desktop: { themes: [...saved.filter((s) => s.name !== label), theme] } });
    setName("");
  };
  const remove = (label: string) => change({ desktop: { themes: saved.filter((s) => s.name !== label) } });
  return (
    <div className="theme-section">
      <div className="theme-grid">
        {PRESETS.map((preset) => {
          const [title, hint] = presetName(t, preset.id);
          return (
            <div key={preset.id} className="theme-card">
              <Preview widgets={preset.theme.widgets} />
              <div className="theme-text"><strong>{title}</strong><span>{hint}</span></div>
              <button type="button" className="tonal-button" onClick={() => apply(preset.theme, preset.variant)}>{t.applyTheme}</button>
            </div>
          );
        })}
        {saved.map((theme) => (
          <div key={theme.name} className="theme-card mine">
            <Preview widgets={theme.widgets} />
            <div className="theme-text"><strong>{theme.name}</strong><span>{t.themeMineHint}</span></div>
            <div className="theme-actions">
              <button type="button" className="tonal-button" onClick={() => apply(theme)}>{t.applyTheme}</button>
              <button type="button" className="text-link" onClick={() => remove(theme.name)}>{t.deleteTheme}</button>
            </div>
          </div>
        ))}
      </div>
      <div className="theme-save">
        <input type="text" value={name} placeholder={t.themeNamePlaceholder} aria-label={t.themeNamePlaceholder}
          maxLength={40} onChange={(e) => setName(e.target.value)} />
        <button type="button" className="tonal-button" onClick={saveCurrent}>{t.saveTheme}</button>
      </div>
    </div>
  );
}
