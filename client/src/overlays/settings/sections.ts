import type { ComponentType } from "react";
import {
  IconAdjustments,
  IconArrowsExchange,
  IconBell,
  IconBuildingBank,
  IconChartCandle,
  IconCode,
  IconLayoutDashboard,
  IconListDetails,
  IconNews,
  IconPalette,
  IconShieldLock,
  IconStack2,
  IconWallet,
  type Icon,
} from "@tabler/icons-react";
import { AdvancedSection } from "@/overlays/settings/sections/AdvancedSection";
import { AppearanceSection } from "@/overlays/settings/sections/AppearanceSection";
import { GeneralSection } from "@/overlays/settings/sections/GeneralSection";
import { LayoutsSection } from "@/overlays/settings/sections/LayoutsSection";
import { NotificationsSection } from "@/overlays/settings/sections/NotificationsSection";
import { SecuritySection } from "@/overlays/settings/sections/SecuritySection";
import { TradingSection } from "@/overlays/settings/sections/TradingSection";
import { VenuesSection } from "@/overlays/settings/sections/VenuesSection";
import { WalletSection } from "@/overlays/settings/sections/WalletSection";
import { ChartSection, NewsSection, OrdersSection, PositionsSection } from "@/overlays/settings/sections/WidgetSections";

export type SettingsSectionId =
  | "general"
  | "wallet"
  | "security"
  | "trading"
  | "venues"
  | "layouts"
  | "notifications"
  | "appearance"
  | "advanced"
  | "chart"
  | "positions"
  | "orders"
  | "news";

export type SettingsGroup = "Global" | "Widgets";

type SettingsSection = { id: SettingsSectionId; label: string; group: SettingsGroup; icon: Icon; Content: ComponentType };

export const SETTINGS_GROUPS: SettingsGroup[] = ["Global", "Widgets"];

export const SETTINGS_SECTIONS: SettingsSection[] = [
  { id: "general", label: "General", group: "Global", icon: IconAdjustments, Content: GeneralSection },
  { id: "wallet", label: "Wallet", group: "Global", icon: IconWallet, Content: WalletSection },
  { id: "security", label: "Security", group: "Global", icon: IconShieldLock, Content: SecuritySection },
  { id: "trading", label: "Trading", group: "Global", icon: IconArrowsExchange, Content: TradingSection },
  { id: "venues", label: "Venues", group: "Global", icon: IconBuildingBank, Content: VenuesSection },
  { id: "layouts", label: "Layouts", group: "Global", icon: IconLayoutDashboard, Content: LayoutsSection },
  { id: "notifications", label: "Notifications", group: "Global", icon: IconBell, Content: NotificationsSection },
  { id: "appearance", label: "Appearance", group: "Global", icon: IconPalette, Content: AppearanceSection },
  { id: "advanced", label: "Advanced", group: "Global", icon: IconCode, Content: AdvancedSection },
  { id: "chart", label: "Chart", group: "Widgets", icon: IconChartCandle, Content: ChartSection },
  { id: "positions", label: "Positions", group: "Widgets", icon: IconStack2, Content: PositionsSection },
  { id: "orders", label: "Orders", group: "Widgets", icon: IconListDetails, Content: OrdersSection },
  { id: "news", label: "News", group: "Widgets", icon: IconNews, Content: NewsSection },
];
