/**
 * Steps the stored theme through system → light → dark → system, one click at
 * a time.
 *
 * There is no three-way switch or dropdown here: the header already has one
 * pattern for a control this small — `KindFilter`'s single trigger — and a
 * cycling icon button follows it rather than adding a second interaction
 * shape for one more preference.
 */

import { Monitor, Moon, Sun } from "lucide-react";

import { Button } from "@/components/ui/button";
import type { Theme } from "@/state/preferences";
import { THEME_CYCLE } from "@/state/theme";
import { cn } from "@/lib/utils";

export interface ThemeToggleProps {
  theme: Theme;
  onChange: (next: Theme) => void;
  className?: string;
}

const ICON: Record<Theme, typeof Monitor> = {
  system: Monitor,
  light: Sun,
  dark: Moon,
};

const LABEL: Record<Theme, string> = {
  system: "Theme: system",
  light: "Theme: light",
  dark: "Theme: dark",
};

/** The header's theme control: current theme's icon, next theme on click. */
export function ThemeToggle({ theme, onChange, className }: ThemeToggleProps) {
  const Icon = ICON[theme];
  const next = THEME_CYCLE[(THEME_CYCLE.indexOf(theme) + 1) % THEME_CYCLE.length]!;

  return (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      className={cn("h-8 w-8 text-muted-foreground", className)}
      aria-label={LABEL[theme]}
      title={`Switch to ${next} theme`}
      onClick={() => {
        onChange(next);
      }}
    >
      <Icon aria-hidden="true" />
    </Button>
  );
}
