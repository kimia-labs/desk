import Image from "next/image";
import { COINS } from "@/content/coins";
import s from "./CoinMosaic.module.css";

/** Mission mosaic: 8 x 5 tiles, one coin each (no repeats), tinted in that coin's brand colours. */
export function CoinMosaic() {
  return (
    <div className={s.mosaic}>
      {COINS.map(([coin, a, b], i) => (
        <div key={coin} className={s.tile} style={{ background: `linear-gradient(${i % 2 ? 180 : 0}deg, ${a}, ${b})` }}>
          <Image className={s.coin} src={`/tokens/${coin}`} alt="" width={32} height={32} />
        </div>
      ))}
    </div>
  );
}
