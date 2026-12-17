interface Props {
  value: number;
  label: string;
  thick?: boolean;
}

/** Amber = in progress (Leader Tape Rule). */
export function ProgressBar({ value, label, thick = false }: Props) {
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={value}
      className={`w-full overflow-hidden bg-rule ${thick ? "h-1 rounded-xs" : "h-0.5 rounded-[1px]"}`}
    >
      <div className="h-full bg-leader-amber" style={{ width: `${value}%` }} />
    </div>
  );
}
