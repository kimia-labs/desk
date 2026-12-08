import { type LegalDoc, text } from "./types";

// Facts here are checked against the desk app; re-check sections 03–06 and 09 when signing, venues or fees change.
export const TERMS: LegalDoc = {
  title: "Terms of Use",
  lede: "The agreement between you and Kimia for Kimia Desk.",
  updatedAt: "December 2026",
  intro: [
    "These terms govern your use of Kimia Desk, the macOS application, and the website at desk.kimia.live, both operated by KIMIA (“Kimia”, “we”, “us”).",
    "By downloading or using Kimia Desk you agree to these terms. If you do not agree, do not use it.",
  ],
  sections: [
    {
      id: "what-it-is",
      title: "What Kimia Desk is",
      blocks: text(
        "Kimia Desk is software that runs on your Mac. It shows market data and lets you place orders on third party venues: perpetual futures on Pacifica and Phoenix, and prediction markets on Jupiter Predict.",
        "Kimia is not an exchange, a broker, a bank, a custodian, an investment adviser, or a money transmitter. We do not match orders, hold deposits, or take the other side of your trades. The venues do that, under their own terms.",
      ),
    },
    {
      id: "eligibility",
      title: "Eligibility",
      blocks: text(
        "You may use Kimia Desk only if you are at least 18 years old and legally permitted to trade leveraged derivatives and prediction markets where you live.",
        "You may not use it if you are located in, or a resident of, a jurisdiction where these products are prohibited, or if you are subject to sanctions administered by any relevant authority. Each venue may apply its own restrictions on top of ours. You are responsible for knowing which laws apply to you.",
      ),
    },
    {
      id: "keys",
      title: "Your wallet and your keys",
      blocks: text(
        "Kimia Desk is non-custodial. Keys you create or import are stored encrypted on your Mac and opened with your password or Touch ID. They are never sent to us, and we never hold, control, or take possession of your assets.",
        "You are solely responsible for your keys, your seed phrase, your wallet password, and the security of your Mac. Back up your seed phrase. We cannot recover keys, reset a wallet password, reverse a transaction, or restore access to a lost wallet.",
      ),
    },
    {
      id: "signing",
      title: "Signing and approvals",
      blocks: text(
        "Every order is signed on your Mac. While a session you have unlocked is active, trades may be signed without a further prompt, for the idle period you choose in settings. Withdrawals, deposits, approvals and key export always ask for confirmation.",
        "To trade on Pacifica, Kimia Desk can create a separate agent key on your Mac and register it with your Pacifica account. Kimia Desk uses it to sign trades only and never to withdraw. You can revoke it through Pacifica at any time; revoking does not close open positions.",
      ),
    },
    {
      id: "orders",
      title: "Orders",
      blocks: text(
        "An order is final once a venue accepts it or it is confirmed on chain. Kimia Desk tracks each order by its own ID, and keeps a record on your Mac of transactions it sends on chain, so an order is not sent twice and its outcome can be worked out if the connection drops. We do not guarantee that any order is executed, filled, or filled at a particular price or time.",
        "Prediction market transactions are simulated before you sign them, as a safety check. A passed check is not a guarantee of the transaction’s result.",
      ),
    },
    {
      id: "market-data",
      title: "Market data",
      blocks: text(
        "Prices, order books, events, odds, news and other data come from the venues, Polymarket, news sources and our servers. They can be delayed, incomplete or wrong. A merged order book is a combined view; each order is still sent to one venue. Check what you need before you trade.",
      ),
    },
    {
      id: "no-advice",
      title: "No advice",
      blocks: text(
        "Nothing in Kimia Desk or on our website is financial, investment, legal, or tax advice.",
        "Rates, odds, projections, backtests and historical figures are information, not recommendations or promises. Past results do not predict future returns. You make your own decisions and bear their consequences.",
      ),
    },
    {
      id: "risk",
      title: "Risk",
      blocks: text(
        "Trading with Kimia Desk can lose you money, including all of it.",
        "Leveraged positions can be liquidated, and venues can auto-deleverage a position that is otherwise safe. Funding can turn against you. Prediction market positions can resolve to zero, and resolutions can be disputed or delayed. A venue or network can fail, halt withdrawals, or be compromised. Smart contracts and software, including Kimia Desk, can contain defects. Network congestion can delay or drop transactions.",
        "You accept these risks. Do not commit funds you cannot afford to lose entirely.",
      ),
    },
    {
      id: "fees",
      title: "Fees",
      blocks: text(
        "Venue trading fees, network fees, priority fees and price slippage are charged by third parties and are not ours.",
        "Kimia Desk does not currently charge a fee of its own. If we introduce one, we will show it in the app before you confirm an affected order.",
      ),
    },
    {
      id: "third-parties",
      title: "Third party services",
      blocks: text(
        "Kimia Desk depends on services we do not control, including Pacifica, Phoenix, Jupiter, Polymarket, Solana network and RPC providers, news sources, and Apple’s macOS and Touch ID.",
        "Your use of those services is governed by their terms, not ours. We are not responsible for their acts, omissions, outages, or losses they cause.",
      ),
    },
    {
      id: "availability",
      title: "Availability and updates",
      blocks: text(
        "Kimia Desk is provided without any guarantee of uptime. We may change, suspend or discontinue any part of it, including our market data servers, at any time and with or without notice.",
        "If Kimia Desk or our servers are unavailable, your positions remain open at the venues and can be managed there directly.",
      ),
    },
    {
      id: "licence",
      title: "Licence and acceptable use",
      blocks: text(
        "We grant you a personal, revocable, non-exclusive, non-transferable licence to use Kimia Desk. Kimia Desk, its design and its name remain ours.",
        "You agree not to use Kimia Desk to break the law, evade sanctions, launder money, manipulate markets, or defraud anyone, and not to attack, overload, or attempt to gain unauthorised access to our systems.",
      ),
    },
    {
      id: "no-warranty",
      title: "No warranty",
      blocks: text(
        "Kimia Desk is provided “as is” and “as available”, without warranties of any kind, express or implied, including merchantability, fitness for a particular purpose, and non-infringement.",
        "We do not warrant that it will be uninterrupted, error-free or secure, or that it will produce any particular result.",
      ),
    },
    {
      id: "liability",
      title: "Limitation of liability",
      blocks: text(
        "To the maximum extent permitted by law, we are not liable for any indirect, incidental, special, consequential, or exemplary damages, or for lost profits, lost opportunity, or trading losses, arising from your use of Kimia Desk.",
        "Our total aggregate liability arising out of these terms is limited to the greater of the fees you paid us in the twelve months before the claim, or one hundred United States dollars.",
        "Some jurisdictions do not allow these limits, in which case they apply to the fullest extent permitted.",
      ),
    },
    {
      id: "changes",
      title: "Changes",
      blocks: text(
        "We may update these terms. Material changes will be reflected in the date above and, where practical, announced in the app.",
        "Continuing to use Kimia Desk after a change means you accept the revised terms.",
      ),
    },
    {
      id: "ending",
      title: "Ending your use",
      blocks: text(
        "You may stop at any time. Close or manage your positions at the venues, revoke any agent key you registered, and back up your seed phrase before you delete the app or its wallet file.",
        "We may suspend or end your access at any time, including where we believe your use violates these terms or applicable law. This does not affect your ability to manage positions directly at the venues.",
      ),
    },
  ],
};
