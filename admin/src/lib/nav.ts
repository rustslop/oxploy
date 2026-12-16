import {
	Activity,
	ArrowLeftRight,
	BarChart3,
	Blocks,
	Bot,
	Boxes,
	Bell,
	Clock,
	Workflow,
	ClipboardList,
	Database,
	Earth,
	FileCode2,
	FileText,
	Folder,
	Eye,
	Gauge,
	GitBranch,
	Globe,
	House,
	Fingerprint,
	KeyRound,
	KeySquare,
	LayoutDashboard,
	ListOrdered,
	MonitorSmartphone,
	Network,
	Package,
	Palette,
	PieChart,
	RadioTower,
	RefreshCw,
	Rocket,
	Route,
	ScrollText,
	Server,
	Shield,
	ShieldCheck,
	SlidersHorizontal,
	SquareTerminal,
	Tag,
	User,
	Users,
	Variable,
	Wrench,
	Vault,
} from "lucide-svelte";
import type { FeatureMaturity } from "$lib/api/feature-maturity";

/** One page of the sidebar. `feature` names the entry of the maturity registry the page shows the label of. */
export type NavItem = {
	title: string;
	url: string;
	icon: typeof House;
	feature?: FeatureMaturity["key"];
};

export type NavGroup = { label: string; items: NavItem[] };

/**
 * The pages of the sidebar, in three groups: what is deployed (Projects), what it runs on (Servers),
 * and the account, the organization and the panel (Settings). The titles and the paths are also what
 * names the page in the breadcrumb and in the title of the tab.
 */
export const navGroups: NavGroup[] = [
	{
		label: "Projects",
		items: [
			{ title: "Home", url: "/dashboard", icon: House },
			{ title: "Overview", url: "/dashboard/overview", icon: LayoutDashboard },
			{ title: "Projects", url: "/dashboard/projects", icon: Folder },
			{ title: "Deployments", url: "/dashboard/deployments", icon: Rocket, feature: "job-queue" },
			{ title: "Deployment queue", url: "/dashboard/deployments/queue", icon: ListOrdered, feature: "job-queue" },
			{ title: "Schedules", url: "/dashboard/schedules", icon: Clock, feature: "schedules" },
			{ title: "Automation", url: "/dashboard/automation", icon: Workflow },
		],
	},
	{
		label: "Servers",
		items: [
			{ title: "Servers", url: "/dashboard/settings/servers", icon: Server },
			{ title: "Web Server", url: "/dashboard/settings/server", icon: Activity, feature: "proxy-and-domains" },
			{ title: "Proxy", url: "/dashboard/settings/proxy", icon: Route, feature: "proxy-and-domains" },
			{ title: "Docker", url: "/dashboard/docker", icon: Blocks },
			{ title: "Monitoring", url: "/dashboard/monitoring", icon: BarChart3, feature: "monitoring" },
		{ title: "Log Drains", url: "/dashboard/settings/log-drains", icon: ScrollText, feature: "monitoring" },
		{ title: "Telemetry", url: "/dashboard/settings/telemetry", icon: RadioTower },
			{ title: "Observability", url: "/dashboard/observability", icon: Eye },
			{ title: "App services", url: "/dashboard/app-services", icon: Database },
		{ title: "Terminals", url: "/dashboard/settings/terminals", icon: SquareTerminal },
			{ title: "Swarm", url: "/dashboard/swarm", icon: PieChart },
			{ title: "Traefik", url: "/dashboard/traefik", icon: FileCode2, feature: "proxy-and-domains" },
			{ title: "Requests", url: "/dashboard/requests", icon: Globe },
			{ title: "Access Logs", url: "/dashboard/access-logs", icon: FileText },
			{ title: "Cluster", url: "/dashboard/settings/cluster", icon: Boxes },
			{ title: "Mesh & Federation", url: "/dashboard/settings/mesh", icon: Network },
			{ title: "SSH Keys", url: "/dashboard/settings/ssh-keys", icon: KeyRound },
			{ title: "Networks", url: "/dashboard/settings/networks", icon: Network },
			{ title: "Certificates", url: "/dashboard/settings/certificates", icon: ShieldCheck, feature: "proxy-and-domains" },
			{ title: "DNS Providers", url: "/dashboard/settings/dns", icon: Earth, feature: "proxy-and-domains" },
			{ title: "Redirects", url: "/dashboard/settings/redirects", icon: ArrowLeftRight, feature: "proxy-and-domains" },
		],
	},
	{
		label: "Settings",
		items: [
			{ title: "Profile", url: "/dashboard/settings/profile", icon: User },
			{ title: "Users", url: "/dashboard/settings/users", icon: Users, feature: "roles-and-permissions" },
			{ title: "Groups", url: "/dashboard/settings/groups", icon: Users, feature: "roles-and-permissions" },
			{ title: "API Keys", url: "/dashboard/settings/api-keys", icon: KeySquare, feature: "roles-and-permissions" },
			{ title: "Authentication", url: "/dashboard/settings/authentication", icon: Fingerprint, feature: "roles-and-permissions" },
			{ title: "Two-Factor Auth", url: "/dashboard/settings/2fa", icon: Shield },
			{ title: "Sessions", url: "/dashboard/settings/sessions", icon: MonitorSmartphone },
			{ title: "Audit Logs", url: "/dashboard/settings/audit-logs", icon: ClipboardList },
			{ title: "Instance", url: "/dashboard/settings/instance", icon: SlidersHorizontal },
			{ title: "Updates", url: "/dashboard/settings/updates", icon: RefreshCw },
			{ title: "Branding", url: "/dashboard/settings/branding", icon: Palette },
			{ title: "Notifications", url: "/dashboard/settings/notifications", icon: Bell },
			{ title: "Git Providers", url: "/dashboard/settings/git-providers", icon: GitBranch, feature: "git-providers" },
			{ title: "Secrets", url: "/dashboard/settings/secrets", icon: Vault, feature: "secrets-and-variables" },
			{ title: "Shared Variables", url: "/dashboard/settings/variables", icon: Variable, feature: "secrets-and-variables" },
			{ title: "AI", url: "/dashboard/settings/ai", icon: Bot, feature: "ai" },
			{ title: "Tags", url: "/dashboard/settings/tags", icon: Tag },
			{ title: "Registry", url: "/dashboard/settings/registry", icon: Package },
			{ title: "Developer Tools", url: "/dashboard/settings/developer-tools", icon: Wrench },
			{ title: "S3 Destinations", url: "/dashboard/settings/destinations", icon: Database },
			{ title: "Deployments", url: "/dashboard/settings/deployments", icon: Gauge, feature: "builds" },
		],
	},
];

/** Every page of the sidebar, in the order it is shown. */
export const navItems: NavItem[] = navGroups.flatMap((group) => group.items);
