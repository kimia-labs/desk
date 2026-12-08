import shared from "@/styles/shared.module.css";
import { Chip, Fingerprint, Vault } from "../art/KeyArt";
import s from "./SecurityKeys.module.css";

const CARDS = [
  { art: <Chip />, stat: "Secure Enclave", body: "Keys are sealed by the Secure Enclave and kept in your Keychain." },
  { art: <Fingerprint />, stat: "Touch ID", body: "Unlock once for 1–60 minutes, set by you. Withdrawals and approvals always ask." },
  { art: <Vault />, stat: "Keychain", body: "Your keys stay in your Mac's Keychain. Zero ever leave it." },
];

export function SecurityKeys() {
  return (
    <section className={s.keys}>
      <h2 className={`${shared.h2} ${shared.center}`}>Hardware-grade keys for every order you send</h2>
      <p className={s.sub}>
        Keys are sealed by the Secure Enclave and unlocked with Touch ID. Withdrawals and approvals always ask,
        whatever the window.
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
