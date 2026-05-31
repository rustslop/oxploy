<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/actions/show-storage-actions.tsx
  //! and dokploy/apps/dokploy/server/api/routers/settings.ts (getDockerDiskUsage)

  Displays Docker disk usage stats (images, containers, volumes, build cache, networks)
  with size and reclaimable information. Matches Dokploy's storage panel layout exactly.

  Props:
    serverId — optional server ID for remote server stats
-->
<script lang="ts">
	import HardDrive from "@lucide/svelte/icons/hard-drive";
	import Box from "@lucide/svelte/icons/box";
	import Database from "@lucide/svelte/icons/database";
	import Network from "@lucide/svelte/icons/network";
	import Layers from "@lucide/svelte/icons/layers";
	import Container from "@lucide/svelte/icons/container";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { Badge } from "$lib/components/ui/badge";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import { useDockerDiskUsage } from "$lib/api/queries/docker";
	import type { DockerDiskUsageItem } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface CleanupStatsProps {
		/** Optional server ID for remote server stats */
		serverId?: string;
	}

	let { serverId }: CleanupStatsProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let { data, isLoading, refetch } = useDockerDiskUsage(serverId);

	// ── Helpers ──────────────────────────────────────────────────────────

	type ResourceType = "Images" | "Containers" | "Local Volumes" | "Build Cache" | "Networks";

	const resourceIcons: Record<string, typeof Box> = {
		"Images": Box,
		"Containers": Container,
		"Local Volumes": Database,
		"Build Cache": Layers,
		"Networks": Network,
	};

	function getIcon(type: string): typeof Box {
		return resourceIcons[type] ?? HardDrive;
	}

	function formatReclaimable(reclaimable: string): string {
		if (!reclaimable || reclaimable === "0B") return "-";
		return reclaimable;
	}

	function parsePercent(reclaimable: string): number | null {
		const match = reclaimable.match(/\((\d+)%\)/);
		return match ? parseInt(match[1], 10) : null;
	}

	// ── Public refetch ───────────────────────────────────────────────────

	export function refresh() {
		refetch();
	}
</script>

<!--
  Visual parity: matches Dokploy's storage info panel exactly.
  Card with table layout showing Docker resource types, total count,
  active count, size, and reclaimable space. Same Badge styling for
  reclaimable percentages.
-->
<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl">
	<div class="rounded-xl bg-background shadow-md">
		<CardHeader>
			<CardTitle class="text-xl flex flex-row gap-2">
				<HardDrive class="size-6 text-muted-foreground self-center" />
				Docker Disk Usage
			</CardTitle>
			<CardDescription>Overview of Docker resource disk usage and reclaimable space.</CardDescription>
		</CardHeader>
		<CardContent class="space-y-4 py-4 border-t">
			{#if isLoading}
				<div class="flex items-center justify-center py-8">
					<Spinner size="md" />
				</div>
			{:else if data && data.length > 0}
				<Table>
					<TableHeader>
						<TableRow>
							<TableHead class="w-[180px]">Type</TableHead>
							<TableHead class="text-right">Total</TableHead>
							<TableHead class="text-right">Active</TableHead>
							<TableHead class="text-right">Size</TableHead>
							<TableHead class="text-right">Reclaimable</TableHead>
						</TableRow>
					</TableHeader>
					<TableBody>
						{#each data as item (item.type)}
							{@const Icon = getIcon(item.type)}
							{@const pct = parsePercent(item.reclaimable)}
							<TableRow>
								<TableCell>
									<div class="flex items-center gap-2">
										<Icon class="size-4 text-muted-foreground" />
										<span class="font-medium">{item.type}</span>
									</div>
								</TableCell>
								<TableCell class="text-right">{item.totalCount}</TableCell>
								<TableCell class="text-right">{item.active}</TableCell>
								<TableCell class="text-right font-mono text-sm">{item.size}</TableCell>
								<TableCell class="text-right">
									{#if pct !== null && pct > 0}
										<Badge variant={pct > 50 ? "destructive" : pct > 20 ? "yellow" : "secondary"}>
											{formatReclaimable(item.reclaimable)}
										</Badge>
									{:else}
										<span class="text-muted-foreground">-</span>
									{/if}
								</TableCell>
							</TableRow>
						{/each}
					</TableBody>
				</Table>
			{:else}
				<div class="text-sm text-muted-foreground text-center py-8">
					No disk usage data available.
				</div>
			{/if}
		</CardContent>
	</div>
</Card>
