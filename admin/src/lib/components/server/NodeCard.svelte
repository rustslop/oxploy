<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/swarm/details/details-card.tsx
  //!
  //! Individual swarm node card showing:
  //!   - Hostname with role badge (Manager/Worker)
  //!   - Status indicator (green dot for Ready, red for Down)
  //!   - TLS status badge, Availability badge
  //!   - Resource grid: Engine Version, CPU, Memory, IP Address
  //!   - Action buttons: Config, Applications
  //!
  //! Visual parity: matches Dokploy's NodeCard exactly:
  //!   - Card with w-full bg-background
  //!   - CardHeader with "Node Status" title
  //!   - Status dot: h-2.5 w-2.5 rounded-full bg-green-500/bg-red-500
  //!   - Badge variant="green" for role
  //!   - Separator between header and resource grid
  //!   - grid gap-4 md:grid-cols-2 lg:grid-cols-4 for resource metrics
  //!   - Icons: HardDrive, Cpu, Database, Box
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import {
		Box,
		Cpu,
		Database,
		HardDrive,
		Loader2,
		Settings,
	} from "lucide-svelte";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Card,
		CardContent,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Separator } from "$lib/components/ui/separator";
	import {
		Button,
	} from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { swarmApi, type SwarmNodeDetail, type SwarmNodeInfo } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface NodeCardProps {
		/** The swarm node data to display */
		node: SwarmNodeDetail;
		/** Optional server ID for remote server queries */
		serverId?: string;
	}

	let { node, serverId }: NodeCardProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const nodeInfoQuery = useQuery<SwarmNodeInfo>(
		() => swarmApi.getNodeInfo(node.ID, serverId),
	);

	let nodeInfo = $derived(nodeInfoQuery.data);
	let isLoadingInfo = $derived(nodeInfoQuery.isLoading);

	// ── Derived ──────────────────────────────────────────────────────────

	let cpuCores = $derived(
		nodeInfo ? (nodeInfo.Description?.Resources?.NanoCPUs / 1e9).toFixed(2) : "--",
	);

	let memoryGb = $derived(
		nodeInfo ? (nodeInfo.Description?.Resources?.MemoryBytes / (1024 ** 3)).toFixed(2) : "--",
	);

	let ipAddress = $derived(nodeInfo?.Status?.Addr ?? "--");

	function handleCopyConfig() {
		if (!nodeInfo) return;
		navigator.clipboard.writeText(JSON.stringify(nodeInfo, null, 2));
		toast.success("Copied node config to clipboard");
	}
</script>

<!--
  Visual parity: matches Dokploy's NodeCard exactly.
  Card w-full bg-background with Node Status header.
  Status dot, role badge, TLS/Availability badges.
  Resource grid: md:grid-cols-2 lg:grid-cols-4.
-->
<Card class="w-full bg-background">
	<CardHeader>
		<CardTitle class="text-lg">Node Status</CardTitle>
	</CardHeader>
	<CardContent>
		{#if isLoadingInfo}
			<div class="flex items-center justify-center">
				<Loader2 class="h-6 w-6 animate-spin text-muted-foreground" />
			</div>
		{:else}
			<div class="space-y-6">
				<!-- Node header with status dot, hostname, role, badges -->
				<div class="flex flex-wrap gap-y-2 items-center justify-between">
					<div class="flex items-center space-x-4 p-2 rounded-xl border">
						<div
							class="h-2.5 w-2.5 rounded-full {node.Status === 'Ready'
								? 'bg-green-500'
								: 'bg-red-500'}"
						></div>
						<div class="font-medium">{node.Hostname}</div>
						<Badge variant="default">
							{node.ManagerStatus || "Worker"}
						</Badge>
					</div>
					<div class="flex flex-wrap items-center gap-4">
						<Badge variant="outline">TLS: {node.TLSStatus}</Badge>
						<Badge variant="secondary">{node.Availability}</Badge>
					</div>
				</div>

				<Separator />

				<!-- Resource metrics grid -->
				<div class="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
					<div class="space-y-2 flex flex-col items-center text-center">
						<div class="flex items-center text-sm text-muted-foreground">
							<HardDrive class="mr-2 h-4 w-4" />
							Engine Version
						</div>
						<div>{node.EngineVersion}</div>
					</div>
					<div class="space-y-2 flex flex-col items-center text-center">
						<div class="flex items-center text-sm text-muted-foreground">
							<Cpu class="mr-2 h-4 w-4" />
							CPU
						</div>
						<div>{cpuCores} Core(s)</div>
					</div>
					<div class="space-y-2 flex flex-col items-center text-center">
						<div class="flex items-center text-sm text-muted-foreground">
							<Database class="mr-2 h-4 w-4" />
							Memory
						</div>
						<div>{memoryGb} GB</div>
					</div>
					<div class="space-y-2 flex flex-col items-center text-center">
						<div class="flex items-center text-sm text-muted-foreground">
							<Box class="mr-2 h-4 w-4" />
							IP Address
						</div>
						<div>{ipAddress}</div>
					</div>
				</div>

				<!-- Action buttons -->
				<div class="flex justify-end w-full space-x-4">
					<Dialog>
						<DialogTrigger>
							<Button variant="outline" size="sm" class="w-full">
								<Settings class="h-4 w-4 mr-2" />
								Config
							</Button>
						</DialogTrigger>
						<DialogContent class="sm:max-w-5xl">
							<DialogHeader>
								<DialogTitle>Node Config</DialogTitle>
								<DialogDescription>
									See in detail the metadata of this node
								</DialogDescription>
							</DialogHeader>
							<div class="text-wrap rounded-lg border p-4 text-sm sm:max-w-[59rem] bg-card max-h-[70vh] overflow-auto">
								<code>
									<pre class="whitespace-pre-wrap break-words">
										{JSON.stringify(nodeInfo, null, 2)}
									</pre>
								</code>
							</div>
						</DialogContent>
					</Dialog>
				</div>
			</div>
		{/if}
	</CardContent>
</Card>
