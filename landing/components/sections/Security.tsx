import shared from "@/styles/shared.module.css";
import { SolanaMark } from "../art/SolanaMark";
import s from "./Security.module.css";

export function Security() {
  return (
    <section className={s.security} id="security">
      <div className={s.arcLeft}>
        <SolanaMark width={340} />
      </div>
      <div className={s.arcRight}>
        <SolanaMark width={340} />
      </div>
      <h2 className={`${shared.h2} ${shared.center}`}>
        Hardware-grade security.
        <br />
        From Enclave to order.
      </h2>
      <p className={s.sub}>
        Your keys are sealed by the Secure Enclave, unlocked{" "}
        <br />
        by Touch ID, and wiped from memory when your Mac{" "}
        <br />
        sleeps or locks.
      </p>
      <p className={s.caption}>Signed on your Mac · Never on a server</p>
    </section>
  );
}
