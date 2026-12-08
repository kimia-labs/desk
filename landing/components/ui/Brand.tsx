import Image from "next/image";
import s from "./Brand.module.css";

/** Kimia logo with "Desk" beside it in the wordmark's typeface: nav size, or large for the footer. */
export function Brand({ large = false, className = "" }: { large?: boolean; className?: string }) {
  return (
    <span className={`${large ? s.large : s.brand} ${className}`}>
      {large ? (
        <Image src="/kimia-logo.png" alt="Kimia" width={176} height={50} />
      ) : (
        <Image src="/kimia-logo.png" alt="Kimia" width={92} height={26} priority />
      )}
      <span className={s.word}>Desk</span>
    </span>
  );
}
