import { type LegalDoc, text } from "./types";

// Facts here are checked against the desk app; re-check sections 02–05 when storage, servers or providers change.
export const PRIVACY: LegalDoc = {
  title: "Privacy Policy",
  lede: "What stays on your Mac, what leaves it, and where it goes.",
  updatedAt: "December 2026",
  intro: [
    "This policy explains how Kimia (“Kimia”, “we”, “us”) handles information when you use Kimia Desk, the macOS application, and the website at desk.kimia.live.",
  ],
  sections: [
    {
      id: "summary",
      title: "Summary",
      blocks: text(
        "Kimia Desk runs on your Mac. There is no Kimia account, no email required to trade, and no identity verification. Your keys never leave your Mac.",
        "We do not run analytics, advertising, crash reporting or behavioural tracking in the app or on the website, and we do not sell or rent information about you.",
      ),
    },
    {
      id: "on-your-mac",
      title: "What stays on your Mac",
      blocks: [
        { kind: "text", text: "This data is created and kept on your Mac. We cannot access it." },
        {
          kind: "rows",
          head: ["Data", "Why"],
          rows: [
            ["Your keys, in an encrypted wallet file opened by your password or Touch ID", "To sign your orders and transactions"],
            ["Keychain items: the key that lets Touch ID open your wallet, and venue API keys you add", "To unlock your wallet and reach venues that need a key"],
            ["A record of each Phoenix and Jupiter Predict transaction sent, kept for 7 days", "To avoid sending an order twice and to work out its outcome after a dropped connection"],
            ["Your settings and board layouts", "To restore your workspace"],
          ],
        },
        {
          kind: "text",
          text: "Touch ID is handled by macOS. Kimia Desk only learns whether a check passed; your fingerprint is never available to the app or to us.",
        },
      ],
    },
    {
      id: "our-servers",
      title: "What reaches our servers",
      blocks: text(
        "By default Kimia Desk gets live market data from our server. The server receives your IP address, the markets you subscribe to, and request times, and keeps technical logs to run the service and limit abuse.",
        "Our server does not receive your keys, your wallet address, your balances or your orders. It stores market data such as price candles, not information about you.",
      ),
    },
    {
      id: "third-parties",
      title: "What third parties receive from your Mac",
      blocks: [
        {
          kind: "text",
          text: "Kimia Desk talks to these services directly from your Mac. Each sees your IP address and operates under its own privacy policy.",
        },
        {
          kind: "rows",
          head: ["Service", "Role", "What it receives"],
          rows: [
            ["Pacifica", "Venue", "Your wallet address, signed orders, positions and account activity"],
            ["Phoenix", "Venue", "Your wallet address, signed transactions, positions and account activity"],
            ["Jupiter", "Venue (Jupiter Predict)", "Your wallet address, prediction orders and positions"],
            ["Polymarket", "Prediction market data", "Requests for events, odds and prices"],
            ["Solana RPC provider (Helius)", "Blockchain access", "Your wallet address, balance queries and the transactions you send"],
            ["News sources (CryptoPanic and publisher feeds)", "News feed", "Requests for news items"],
          ],
        },
      ],
    },
    {
      id: "website",
      title: "The website",
      blocks: text(
        "desk.kimia.live sets no cookies and runs no analytics. Our hosting provider receives standard request data, including your IP address, to serve the site.",
      ),
    },
    {
      id: "not-collected",
      title: "What we do not collect",
      blocks: text(
        "We do not collect or have access to your private keys, seed phrase, wallet password, or biometric data.",
        "We do not ask for your name, address, date of birth, or any identity document.",
      ),
    },
    {
      id: "blockchain",
      title: "Blockchain data is public and permanent",
      blocks: text(
        "Your transactions are recorded on public blockchains and at the venues. That data is visible to anyone and cannot be deleted, altered, or recalled by us or by you.",
        "A wallet address is pseudonymous, not anonymous. Anyone who links an address to you can see its history.",
      ),
    },
    {
      id: "retention",
      title: "Retention",
      blocks: text(
        "Data on your Mac stays until you delete it. Deleting the wallet file deletes your keys, so back up your seed phrase first.",
        "Server technical logs are kept for a limited operational period and then discarded.",
      ),
    },
    {
      id: "security",
      title: "Security",
      blocks: text(
        "Keys are encrypted at rest, wiped from memory when your Mac sleeps or locks, and never sent to our servers. Our servers hold no keys and sign nothing.",
        "No system is perfectly secure. We cannot guarantee that data stored on your Mac or sent to or from our servers will never be compromised.",
      ),
    },
    {
      id: "rights",
      title: "Your rights",
      blocks: text(
        "Depending on where you live, you may have the right to access, correct, delete or receive a copy of data we hold about you, or to object to some processing. Contact us at the address below and we will respond within the period the law requires.",
        "We cannot delete data recorded on a public blockchain or held by a venue or other third party, because we do not control it.",
      ),
    },
    {
      id: "children",
      title: "Children",
      blocks: text(
        "Kimia Desk is not intended for anyone under 18, and we do not knowingly collect data from children. If you believe a child has provided us data, contact us and we will delete it.",
      ),
    },
    {
      id: "changes",
      title: "Changes",
      blocks: text(
        "We may update this policy. Material changes will be reflected in the date above and, where practical, announced in the app.",
      ),
    },
  ],
};
