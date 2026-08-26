import { clsx } from "clsx";
import type { ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

/**
 * Compose Tailwind class names, letting later classes win over earlier ones in
 * the same utility group. This is the shadcn `cn` helper; every primitive in
 * `src/components/ui` depends on it.
 */
export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
