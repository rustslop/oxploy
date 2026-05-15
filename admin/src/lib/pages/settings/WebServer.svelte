<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Activity, Save, RotateCcw, RefreshCw, CheckCircle2, XCircle, X, Loader2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { serverSettingsApi } from "$lib/api/client";

	let traefikConfig = $state("");
	let toast: { ok: boolean; message: string } | null = $state(null);

	const settings = useQuery(() => serverSettingsApi.get());
	const configQuery = useQuery(async () => {
		const res = await serverSettingsApi.getTraefikConfig();
		return res.config;
	});

	$effect(() => {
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

	function handleSave() {
		saveConfigMut.mutate(traefikConfig);
	}

	function handleReset() {
		if (configQuery.data !== null) {
			traefikConfig = configQuery.data;
		}
	}

	function handleReload() {
		reloadTraefikMut.mutate(undefined as any);
	}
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

					<div class="flex flex-col gap-4">
						<div class="flex items-center justify-between">
							<h2 class="text-sm font-semibold">Traefik Dynamic Configuration</h2>
							<div class="flex items-center gap-2">
								<Button variant="outline" size="sm" onclick={handleReset} disabled={saveConfigMut.isPending}>
									<RotateCcw class="size-3.5" />
									Reset to Default
								</Button>
								<Button variant="outline" size="sm" onclick={handleReload} disabled={reloadTraefikMut.isPending}>
									{#if reloadTraefikMut.isPending}
										<Loader2 class="size-3.5 animate-spin" />
									{:else}
										<RefreshCw class="size-3.5" />
									{/if}
									Reload Traefik
								</Button>
								<Button size="sm" onclick={handleSave} disabled={saveConfigMut.isPending}>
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
