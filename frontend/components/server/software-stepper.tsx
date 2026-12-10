"use client";

import { useState } from "react";
import { Check, ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";

import { SearchableSelect } from "@/components/searchable-select";
import { softwareLogo } from "@/lib/software-logos";
import { cn } from "@/lib/utils";

// Later steps show this many options as quick picks; the rest stay reachable
// through the search field below them.
const QUICK_PICK_LIMIT = 8;

export type SoftwareStep = {
  dirty: boolean;
  entries: string[];
  id: string;
  label: string;
  value: string;
};

function SoftwareLogo({
  className,
  name,
}: {
  className?: string;
  name: string;
}) {
  const src = softwareLogo(name);

  if (!src) {
    return (
      <span
        className={cn(
          "flex shrink-0 items-center justify-center rounded-md bg-muted font-semibold text-muted-foreground uppercase",
          className,
        )}
      >
        {name.slice(0, 2)}
      </span>
    );
  }

  return (
    <img
      alt=""
      src={src}
      className={cn("shrink-0 rounded-md object-cover", className)}
    />
  );
}

function SoftwareGrid({
  entries,
  onSelect,
  value,
}: {
  entries: string[];
  onSelect: (value: string) => void;
  value: string;
}) {
  return (
    <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:grid-cols-4">
      {entries.map((entry) => {
        const selected = entry === value;

        return (
          <button
            key={entry}
            type="button"
            aria-pressed={selected}
            onClick={() => onSelect(entry)}
            className={cn(
              "relative flex items-center gap-3 rounded-lg border bg-card p-3 text-left text-sm font-medium transition-colors hover:bg-accent",
              selected && "border-primary bg-primary/5 ring-1 ring-primary",
            )}
          >
            <SoftwareLogo name={entry} className="size-10 text-sm" />
            <span className="truncate">{entry}</span>
            {selected && (
              <Check className="absolute top-2 right-2 size-3.5 text-primary" />
            )}
          </button>
        );
      })}
    </div>
  );
}

function OptionPicker({
  entries,
  onSelect,
  value,
}: {
  entries: string[];
  onSelect: (value: string) => void;
  value: string;
}) {
  const { t } = useTranslation();
  const quickPicks = entries.slice(0, QUICK_PICK_LIMIT);
  const hasMore = entries.length > QUICK_PICK_LIMIT;

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap gap-2">
        {quickPicks.map((entry) => {
          const selected = entry === value;

          return (
            <button
              key={entry}
              type="button"
              aria-pressed={selected}
              onClick={() => onSelect(entry)}
              className={cn(
                "rounded-md border bg-card px-3 py-1.5 font-mono text-sm transition-colors hover:bg-accent",
                selected &&
                  "border-primary bg-primary text-primary-foreground hover:bg-primary/90",
              )}
            >
              {entry}
            </button>
          );
        })}
      </div>
      {hasMore && (
        <SearchableSelect
          value={quickPicks.includes(value) ? "" : value}
          onChange={onSelect}
          placeholder={t("servers:variablesEditor.searchAll", {
            count: entries.length,
          })}
          options={entries.map((entry) => ({ value: entry }))}
        />
      )}
    </div>
  );
}

export function SoftwareStepper({
  onSelect,
  steps,
  title,
}: {
  onSelect: (stepIndex: number, value: string) => void;
  steps: SoftwareStep[];
  title: string;
}) {
  const { t } = useTranslation();
  const [activeStep, setActiveStep] = useState<number | null>(0);
  const visibleSteps = steps
    .map((step, index) => ({ index, step }))
    .filter(({ index, step }) => index === 0 || step.entries.length > 0);

  const select = (index: number, value: string) => {
    onSelect(index, value);
    const next = visibleSteps.find((entry) => entry.index > index);
    setActiveStep(next ? next.index : null);
  };

  return (
    <div className="overflow-hidden rounded-lg border">
      <h3 className="border-b bg-muted/40 px-4 py-2.5 text-sm font-semibold">
        {title}
      </h3>
      <ol>
        {visibleSteps.map(({ index, step }, position) => {
          const open = activeStep === index;

          return (
            <li key={step.id} className="border-b last:border-b-0">
              <button
                type="button"
                aria-expanded={open}
                onClick={() => setActiveStep(open ? null : index)}
                className="flex w-full items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-accent/50"
              >
                <span
                  className={cn(
                    "flex size-6 shrink-0 items-center justify-center rounded-full border text-xs font-semibold",
                    open
                      ? "border-primary bg-primary text-primary-foreground"
                      : "text-muted-foreground",
                  )}
                >
                  {position + 1}
                </span>
                <span className="text-sm font-medium">{step.label}</span>
                {step.dirty && (
                  <span className="text-xs font-medium text-amber-600">
                    {t("servers:shared.edited")}
                  </span>
                )}
                <span className="ml-auto flex min-w-0 items-center gap-2 text-sm text-muted-foreground">
                  {step.value &&
                    (index === 0 ? (
                      <>
                        <SoftwareLogo
                          name={step.value}
                          className="size-5 text-[10px]"
                        />
                        <span className="truncate">{step.value}</span>
                      </>
                    ) : (
                      <span className="truncate font-mono">{step.value}</span>
                    ))}
                  <ChevronDown
                    className={cn(
                      "size-4 shrink-0 transition-transform",
                      open && "rotate-180",
                    )}
                  />
                </span>
              </button>
              {open && (
                <div className="px-4 pt-1 pb-4">
                  {index === 0 ? (
                    <SoftwareGrid
                      entries={step.entries}
                      value={step.value}
                      onSelect={(value) => select(index, value)}
                    />
                  ) : (
                    <OptionPicker
                      entries={step.entries}
                      value={step.value}
                      onSelect={(value) => select(index, value)}
                    />
                  )}
                </div>
              )}
            </li>
          );
        })}
      </ol>
    </div>
  );
}
