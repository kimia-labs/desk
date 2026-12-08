import { toast } from "sonner";
import { source, toErrorDto } from "@/data/source";

/** Main window entry (nav button, ⌘K). Kept apart from BacktestApp so the main bundle stays light. */
export const openBacktestWindow = () => void source.backtestWindowOpen().catch((e) => toast.error(`Backtest window: ${toErrorDto(e).message}`));
