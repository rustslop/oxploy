<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Activity, Save } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { serverSettingsApi } from "$lib/api/client";

	const settings = useQuery(() => serverSettingsApi.get());
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Web Server</h1>
				<span class="text-xs text-muted-foreground flex items-center gap-2">
					<Activity class="size-3" /> Traefik Configuration
				</span>
			</div>

			{#if settings.isLoading}
				<div class="animate-pulse flex flex-col gap-4">
					{#each Array(4) as _}
						<div class="h-10 bg-muted rounded"></div>
					{/each}
				</div>
			{:else if settings.data}
				<div class="flex flex-col gap-6 max-w-2xl">
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Server Configuration</h2>
						<div class="flex flex-col gap-2">
							<Label>Server IP</Label>
							<Input placeholder="Auto-detected" value={settings.data.server_ip ?? ""} disabled />
						</div>
						<div class="flex flex-col gap-2">
							<Label>Traefik Ports</Label>
							<Input placeholder="80, 443" value={(settings.data.traefik_ports ?? []).join(", ")} disabled />
						</div>
					</div>

					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Features</h2>
						<div class="flex items-center justify-between py-2">
							<span class="text-sm">Monitoring Enabled</span>
							<span class="text-sm text-muted-foreground">{settings.data.monitoring_enabled ? "Yes" : "No"}</span>
						</div>
						<div class="flex items-center justify-between py-2">
							<span class="text-sm">Auto Update</span>
							<span class="text-sm text-muted-foreground">{settings.data.auto_update ? "Enabled" : "Disabled"}</span>
						</div>
					</div>
				</div>
			{/if}
		</div>
	</Card>
</div>
