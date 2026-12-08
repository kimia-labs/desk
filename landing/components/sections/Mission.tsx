import shared from "@/styles/shared.module.css";
import { CoinMosaic } from "../art/CoinMosaic";
import { Grain } from "../art/Grain";
import s from "./Mission.module.css";

export function Mission() {
  return (
    <section className={s.mission} id="mission">
      <div className={s.text}>
        <h2 className={shared.h2}>What&apos;s Kimia Desk?</h2>
        <p className={shared.sub} style={{ fontSize: 13.5, lineHeight: "19.5px" }}>
          <b>A native Mac trading desk for Solana.</b>
          <br />
          Perps on Pacifica and Phoenix, prediction
          <br />
          markets on Jupiter Predict, all on one board,
          <br />
          with keys sealed in your Keychain.
        </p>
      </div>
      <div className={s.art}>
        <CoinMosaic />
        <Grain id="g-m" />
      </div>
    </section>
  );
}
