<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		Activity,
		Save,
		CheckCircle2,
		XCircle,
		X,
		Loader2,
		RefreshCw,
		RotateCcw,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Separator } from "$lib/components/ui/separator";
	import { Switch } from "$lib/components/ui/switch";
	import { Textarea } from "$lib/components/ui/textarea";
	import { serverSettingsApi } from "$lib/api/client";

	let traefikConfig = $state("");
	let httpsEnabled = $state(true);
	let serverIp = $state("");
	let traefikPorts = $state("");
	let monitoringEnabled = $state(false);
	let autoUpdate = $state(false);
	let dockerCleanupEnabled = $state(false);
	let dockerCleanupInterval = $state("30");
	let toast: { ok: boolean; message: string } | null = $state(null);

	const settings = useQuery(() => serverSettingsApi.get());
	const configQuery = useQuery(async () => {
		const res = await serverSettingsApi.getTraefikConfig();
		return res.config;
	});

	$effect(() => {
		if (settings.data) {
			serverIp = settings.data.server_ip ?? "";
			traefikPorts = (settings.data.traefik_ports ?? []).join(", ");
			monitoringEnabled = settings.data.monitoring_enabled ?? false;
			autoUpdate = settings.data.auto_update ?? false;
		}
		if (configQuery.data !== null && traefikConfig === "") {
			traefikConfig = configQuery.data;
		}
	});

	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
	}

	const saveConfigMut = useMutation(
		(config: string) => serverSettingsApi.updateTraefikConfig(config),
		{
			onSuccess: () => {
				showToast(true, "Traefik configuration saved successfully.");
			},
			onError: (err) => {
				showToast(false, `Failed to save: ${err}`);
			},
		},
	);

	const reloadTraefikMut = useMutation(
		() => serverSettingsApi.reloadTraefik(),
		{
			onSuccess: () => {
				showToast(true, "Traefik reloaded successfully.");
			},
			onError: (err) => {
				showToast(false, `Failed to reload Traefik: ${err}`);
			},
		},
	);

	function handleSaveTraefik() {
		saveConfigMut.mutate(traefikConfig);
	}

	function handleResetTraefik() {
		if (configQuery.data !== null) {
			traefikConfig = configQuery.data;
		}
	}

	function handleReloadTraefik() {
		reloadTraefikMut.mutate(undefined as any);
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Server</h1>
				<span class="text-xs text-muted-foreground flex items-center gap-2">
					<Activity class="size-3" /> Server Configuration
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
					<!-- Server Info -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Server Information</h2>
						<div class="flex flex-col gap-2">
							<Label>Server IP</Label>
							<Input placeholder="Auto-detected" value={serverIp} disabled />
						</div>
						<div class="flex flex-col gap-2">
							<Label>Traefik Ports</Label>
							<Input placeholder="80, 443" value={traefikPorts} disabled />
						</div>
						<div class="flex items-center justify-between py-2">
							<div>
								<span class="text-sm font-medium">HTTPS Mode</span>
								<p class="text-xs text-muted-foreground">Enable HTTPS with automatic certificate management</p>
							</div>
							<Switch checked={httpsEnabled} onCheckedChange={(v) => httpsEnabled = v} disabled />
						</div>
					</div>

					<Separator />

					<!-- Features -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Features</h2>
						<div class="flex items-center justify-between py-2">
							<div>
								<span class="text-sm font-medium">Monitoring</span>
								<p class="text-xs text-muted-foreground">Enable resource monitoring for applications</p>
							</div>
							<span class="text-sm text-muted-foreground">{monitoringEnabled ? "Enabled" : "Disabled"}</span>
						</div>
						<div class="flex items-center justify-between py-2">
							<div>
								<span class="text-sm font-medium">Auto Update</span>
								<p class="text-xs text-muted-foreground">Automatically update Oxploy to the latest version</p>
							</div>
							<span class="text-sm text-muted-foreground">{autoUpdate ? "Enabled" : "Disabled"}</span>
						</div>
					</div>

					<Separator />

					<!-- Docker Cleanup -->
					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Docker Cleanup</h2>
						<div class="flex items-center justify-between py-2">
							<div>
								<span class="text-sm font-medium">Automatic Cleanup</span>
								<p class="text-xs text-muted-foreground">Periodically remove unused Docker images and containers</p>
							</div>
							<Switch checked={dockerCleanupEnabled} onCheckedChange={(v) => dockerCleanupEnabled = v} />
						</div>
						{#if dockerCleanupEnabled}
							<div class="flex items-end gap-4">
								<div class="flex-1 max-w-xs">
									<Label>Cleanup Interval (days)</Label>
									<Input type="number" placeholder="30" bind:value={dockerCleanupInterval} />
								</div>
							</div>
						{/if}
					</div>

					<Separator />

					<!-- Traefik Configuration -->
					<div class="flex flex-col gap-4">
						<div class="flex items-center justify-between">
							<h2 class="text-sm font-semibold">Traefik Dynamic Configuration</h2>
							<div class="flex items-center gap-2">
								<Button variant="outline" size="sm" onclick={handleResetTraefik} disabled={saveConfigMut.isPending}>
									<RotateCcw class="size-3.5" />
									Reset
								</Button>
								<Button variant="outline" size="sm" onclick={handleReloadTraefik} disabled={reloadTraefikMut.isPending}>
									{#if reloadTraefikMut.isPending}
										<Loader2 class="size-3.5 animate-spin" />
									{:else}
										<RefreshCw class="size-3.5" />
									{/if}
									Reload
								</Button>
								<Button size="sm" onclick={handleSaveTraefik} disabled={saveConfigMut.isPending}>
									{#if saveConfigMut.isPending}
										<Loader2 class="size-3.5 animate-spin" />
									{:else}
										<Save class="size-3.5" />
									{/if}
									Save
								</Button>
							</div>
						</div>
						{#if configQuery.isLoading}
							<div class="animate-pulse h-64 bg-muted rounded-lg"></div>
						{:else}
							<Textarea
								class="font-mono text-xs min-h-[400px] resize-y"
								placeholder="# Traefik dynamic configuration (YAML)"
								bind:value={traefikConfig}
							/>
						{/if}
					</div>
				</div>
			{/if}
		</div>
	</Card>
</div>

{#if toast}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {toast.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if toast.ok}
			<CheckCircle2 class="size-4" />
		{:else}
			<XCircle class="size-4" />
		{/if}
		<span class="text-sm font-medium">{toast.message}</span>
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => toast = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}
