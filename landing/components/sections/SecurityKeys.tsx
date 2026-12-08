import shared from "@/styles/shared.module.css";
import { Chip, Fingerprint, Vault } from "../art/KeyArt";
import s from "./SecurityKeys.module.css";

const CARDS = [
  { art: <Chip />, stat: "Secure Enclave", body: "With Touch ID on, your wallet key is sealed by the Secure Enclave." },
  { art: <Fingerprint />, stat: "Touch ID", body: "Unlock once per session. It locks after 15, 30 or 60 idle minutes, or when you quit." },
  { art: <Vault />, stat: "Encrypted wallet", body: "Keys live in an encrypted wallet file on your Mac, opened by Touch ID or your password." },
];

export function SecurityKeys() {
  return (
    <section className={s.keys}>
      <h2 className={`${shared.h2} ${shared.center}`}>Hardware-grade keys for every order you send</h2>
      <p className={s.sub}>
        Keys are encrypted on your Mac and unlocked with Touch ID. Withdrawals and approvals always ask,
        even mid-session.
      </p>
      <div className={s.cards}>
        {CARDS.map(({ art, stat, body }) => (
          <article key={stat} className={s.card}>
            <div className={s.art}>{art}</div>
            <div className={s.stat}>{stat}</div>
            <p>{body}</p>
          </article>
        ))}
      </div>
    </section>
  );
}
