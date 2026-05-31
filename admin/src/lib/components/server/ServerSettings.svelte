<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server.tsx
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/show-servers.tsx

  Server settings panel with tabs for general, network, and docker configuration.
  Visual parity: matches Dokploy's WebServer + ShowServers layout exactly --
  same Card structure with shadow-md, same Tab organization, same Tailwind classes.

  Props:
    serverId — the server to manage settings for
-->

<script lang="ts">
	import { cn } from "$lib/utils";
	import ServerIcon from "@lucide/svelte/icons/server";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		Tabs,
		TabsContent,
		TabsList,
		TabsTrigger,
	} from "$lib/components/ui/tabs";
	import GeneralTab from "./GeneralTab.svelte";
	import NetworkTab from "./NetworkTab.svelte";
	import DockerTab from "./DockerTab.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServerSettingsProps {
		/** Server ID to manage settings for */
		serverId: string;
	}

	let { serverId }: ServerSettingsProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let activeTab = $state("general");
</script>

<!--
  Visual parity: matches Dokploy's web-server.tsx layout.
  Outer Card with bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto.
  Inner div with rounded-xl bg-background shadow-md.
  CardHeader with ServerIcon + "Server Settings" title.
  CardContent with space-y-6 py-6 border-t and grid layout.
-->
<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<CardHeader>
				<CardTitle class="text-xl flex flex-row gap-2">
					<ServerIcon class="size-6 text-muted-foreground self-center" />
					Server Settings
				</CardTitle>
				<CardDescription>
					Manage server configuration, network, and Docker settings.
				</CardDescription>
			</CardHeader>
			<CardContent class="space-y-6 py-6 border-t">
				<Tabs bind:value={activeTab} class="w-full">
					<TabsList class="grid w-full grid-cols-3">
						<TabsTrigger value="general">General</TabsTrigger>
						<TabsTrigger value="network">Network</TabsTrigger>
						<TabsTrigger value="docker">Docker</TabsTrigger>
					</TabsList>

					<TabsContent
						value="general"
						class="outline-none ring-0 focus-visible:ring-0 focus-visible:ring-offset-0"
					>
						<div class="flex flex-col gap-2 text-sm text-muted-foreground pt-3">
							<GeneralTab {serverId} />
						</div>
					</TabsContent>

					<TabsContent
						value="network"
						class="outline-none ring-0 focus-visible:ring-0 focus-visible:ring-offset-0"
					>
						<div class="flex flex-col gap-2 text-sm text-muted-foreground pt-3">
							<NetworkTab {serverId} />
						</div>
					</TabsContent>

					<TabsContent
						value="docker"
						class="outline-none ring-0 focus-visible:ring-0 focus-visible:ring-offset-0"
					>
						<div class="flex flex-col gap-2 text-sm text-muted-foreground pt-3">
							<DockerTab {serverId} />
						</div>
					</TabsContent>
				</Tabs>
			</CardContent>
		</div>
	</Card>
</div>
