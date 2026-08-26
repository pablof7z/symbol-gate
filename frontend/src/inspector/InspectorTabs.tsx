import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { cn } from "@/lib/utils";

export type InspectorTab = "review" | "notes";

export interface InspectorTabsProps {
  /** Controlled value. Hoist it when the tab must survive the Sheet/split swap. */
  value?: InspectorTab;
  defaultValue?: InspectorTab;
  onValueChange?: (tab: InspectorTab) => void;
  review: React.ReactNode;
  notes: React.ReactNode;
  className?: string;
}

// Line-style, not boxed and not pills: the container's chip background, padding
// and radius are removed, and the active state is a single underline rule. The
// tabs are a quiet distinction inside one panel, not a navigation control.
const LIST = "h-auto w-full justify-start gap-4 rounded-none border-b bg-transparent p-0";
const TRIGGER =
  "h-auto rounded-none border-b-2 border-transparent bg-transparent px-0 pb-1.5 pt-0 text-[0.75rem] font-normal text-[hsl(var(--sg-secondary))] " +
  "data-[state=active]:border-[hsl(var(--sg-name))] data-[state=active]:bg-transparent data-[state=active]:font-medium " +
  "data-[state=active]:text-[hsl(var(--sg-name))] data-[state=active]:shadow-none";

/**
 * Review / Notes.
 *
 * Switching tabs is presentation only. It replaces the panel's own content and
 * touches neither tree selection nor any review state, because this component
 * holds neither.
 */
export function InspectorTabs({
  value,
  defaultValue = "review",
  onValueChange,
  review,
  notes,
  className,
}: InspectorTabsProps) {
  return (
    <Tabs
      className={cn("flex min-h-0 flex-1 flex-col", className)}
      {...(value !== undefined ? { value } : { defaultValue })}
      {...(onValueChange !== undefined
        ? { onValueChange: (next: string) => onValueChange(next as InspectorTab) }
        : {})}
    >
      <TabsList className={LIST}>
        <TabsTrigger className={TRIGGER} value="review">
          Review
        </TabsTrigger>
        <TabsTrigger className={TRIGGER} value="notes">
          Notes
        </TabsTrigger>
      </TabsList>
      <TabsContent className="mt-3 min-h-0 flex-1" value="review">
        {review}
      </TabsContent>
      <TabsContent className="mt-3 min-h-0 flex-1" value="notes">
        {notes}
      </TabsContent>
    </Tabs>
  );
}
