import type { ReactNode } from "react";
import shared from "@/styles/shared.module.css";
import { OrderPanels, VenueHexes, VenueStack } from "../art/BentoArt";
import { Grain } from "../art/Grain";
import s from "./Features.module.css";

// Three-cell bento in the page's colour-block style: each cell carries a grained colour field
// (Boards greens, Local signing orange to pink, trader-card cyan to indigo) with the art drawn over it
// in dark ink and frosted glass.

function SideField({ id, colors, children }: { id: string; colors: [string, string]; children: ReactNode }) {
  return (
    <div className={s.fieldSide} style={{ background: `linear-gradient(135deg, ${colors[0]}, ${colors[1]})` }}>
      <Grain id={id} opacity={0.45} />
      {children}
    </div>
  );
}

export function Features() {
  return (
    <section className={shared.section}>
      <div className={`${shared.center} ${s.intro}`}>
        <h2 className={shared.h2}>
          Perfect for fast,
          <br />
          cross-venue execution
        </h2>
        <p className={shared.sub}>
          Best price across venues: see Pacifica and Phoenix
          <br />
          depth in one ladder, then send from one ticket.
        </p>
      </div>
      <div className={s.bento}>
        <article className={`${s.card} ${s.tall}`}>
          <h3>Low latency</h3>
          <p>
            Live venue data streams to your board over one WebSocket, with books merged in Rust, so it updates the
            moment the book moves.
          </p>
          {/* grained field in the trader cards' yellow (cyan and pink on the other cells) */}
          <div className={s.fieldBottom} style={{ background: "linear-gradient(135deg, #fcd116, #e0a800)" }}>
            <Grain id="g-bento1" opacity={0.45} />
            <VenueStack className={s.stackArt} />
          </div>
        </article>
        <article className={`${s.card} ${s.narrow}`}>
          <h3>Never double-sent</h3>
          <p>Every order is recorded before it leaves your Mac and reconciled by client ID.</p>
          <SideField id="g-bento2" colors={["#14bfe6", "#0b8fb3"]}>
            <OrderPanels className={s.art} />
          </SideField>
        </article>
        <article className={`${s.card} ${s.narrow}`}>
          <h3>One ticket, every venue</h3>
          <p>Send to Pacifica, Phoenix and Jupiter Predict from the same order ticket.</p>
          <SideField id="g-bento3" colors={["#ff1f5a", "#c8103f"]}>
            <VenueHexes className={s.art} />
          </SideField>
        </article>
      </div>
    </section>
  );
}
