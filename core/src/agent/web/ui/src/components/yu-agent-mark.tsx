import { cn } from "@/lib/utils";

// The brand symbol. While `speaking`, its three bars rise and fall like a
// voice level; the blue dot stays still.
export function YuAgentMark({ speaking = false, className }: { speaking?: boolean; className?: string }) {
  return (
    <svg viewBox="0 0 64 64" aria-hidden="true" className={cn("yu-agent-mark", speaking && "is-speaking", className)}>
      <line x1="7.524" y1="53.369" x2="30.873" y2="9.456" strokeWidth={7.049} pathLength={100} />
      <line x1="23.972" y1="53.369" x2="39.048" y2="25.016" strokeWidth={6.657} pathLength={100} />
      <line x1="39.636" y1="53.369" x2="49.197" y2="35.389" strokeWidth={6.266} pathLength={100} />
      <circle cx="56.084" cy="54.152" r="3.916" />
    </svg>
  );
}
