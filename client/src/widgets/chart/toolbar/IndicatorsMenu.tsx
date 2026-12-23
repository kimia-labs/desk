import { useState } from "react";
import { IconChevronDown, IconPlus, IconX } from "@tabler/icons-react";
import { Button } from "@/components/ui/button";
import { NumericInput } from "@/components/ui/numeric-input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { INDICATOR_KINDS, indicatorId, isValidValue, newIndicator, parseIndicators, type Indicator } from "../indicators";

type Props = { selected: string[]; onChange: (ids: string[]) => void };

/** Active indicators with editable settings, plus buttons to add more (several EMAs are fine). */
export function IndicatorsMenu({ selected, onChange }: Props) {
  const active = parseIndicators(selected);
  const save = (next: Indicator[]) => onChange(next.map(indicatorId));
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="ghost" size="xs" className="text-[11px]">
          Indicators{active.length > 0 && ` · ${active.length}`}
          <IconChevronDown aria-hidden />
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-72 gap-3 text-[12px]">
        {active.length > 0 && (
          <ul className="flex flex-col gap-2">
            {active.map((indicator, i) => (
              // key by position: editing a length must not remount the field being typed in
              <IndicatorRow
                key={`${i}:${indicator.kind}`}
                indicator={indicator}
                onChange={(next) => save(active.map((x, j) => (j === i ? next : x)))}
                onRemove={() => save(active.filter((_, j) => j !== i))}
              />
            ))}
          </ul>
        )}
        <div className="flex flex-wrap gap-1.5">
          {Object.entries(INDICATOR_KINDS).map(([kind, { label }]) => (
            <Button key={kind} size="xs" variant="secondary" onClick={() => save([...active, newIndicator(kind)])}>
              <IconPlus aria-hidden />
              {label}
            </Button>
          ))}
        </div>
      </PopoverContent>
    </Popover>
  );
}

function IndicatorRow({ indicator, onChange, onRemove }: { indicator: Indicator; onChange: (next: Indicator) => void; onRemove: () => void }) {
  const { label, fields } = INDICATOR_KINDS[indicator.kind];
  const [typed, setTyped] = useState(() => indicator.values.map(String));
  const edit = (i: number, value: string) => {
    setTyped(typed.map((v, j) => (j === i ? value : v)));
    if (isValidValue(fields[i], Number(value))) onChange({ ...indicator, values: indicator.values.map((v, j) => (j === i ? Number(value) : v)) });
  };
  return (
    <li className="flex items-center gap-1.5">
      <span className="w-16 shrink-0 font-medium">{label}</span>
      {fields.map((f, i) => (
        <NumericInput
          key={f.key}
          aria-label={`${label} ${f.label}`}
          title={f.label}
          aria-invalid={!isValidValue(f, Number(typed[i]))}
          decimals={f.decimals}
          value={typed[i]}
          onChange={(v) => edit(i, v)}
          className="h-7 w-12 px-1.5 text-center tabular-nums text-[12px]"
        />
      ))}
      <Button size="icon-xs" variant="ghost" aria-label={`Remove ${label}`} onClick={onRemove} className="ml-auto text-muted-foreground">
        <IconX aria-hidden />
      </Button>
    </li>
  );
}
