import shared from "@/styles/shared.module.css";
import { Bricks } from "../art/Bricks";
import s from "./Products.module.css";

export function Products() {
  return (
    <section className={s.products}>
      <div>
        <div className={s.text}>
          <h2 className={shared.h2}>Boards</h2>
          <p className={shared.sub}>
            Drag charts, books, tickets and positions{" "}
            <br />
            into the layout that fits how you trade.
          </p>
          <div className={shared.buttons} style={{ marginTop: 22 }}>
            <a className={shared.pillLight} href="#">Learn more</a>
            <a className={shared.pillDark} href="#">Browse widgets</a>
          </div>
        </div>
        <Bricks a="#16a34a" b="#bbf7a0" seed={3} />
      </div>
      <div>
        <div className={s.text}>
          <h2 className={shared.h2}>Local signing</h2>
          <p className={shared.sub}>
            Your keys never leave your Mac. Everything is{" "}
            <br />
            signed on-device, per venue.
          </p>
          <div className={shared.buttons} style={{ marginTop: 22 }}>
            <a className={shared.pillLight} href="#">Learn more</a>
            <a className={shared.pillDark} href="#">Security model</a>
          </div>
        </div>
        <Bricks a="#f97316" b="#f5a3f0" seed={5} />
      </div>
    </section>
  );
}
