<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { trafficApi } from "$lib/api/client";
	import ResourceForm, { type Field } from "./ResourceForm.svelte";

	// The traffic analytics of one server (OBS-019, P17.S22): whether the access log of its
	// proxy is counted, how a client address is kept, and the proxies whose X-Forwarded-For
	// is believed.
	let { serverId }: { serverId: string } = $props();

	const settings = useQuery(() => trafficApi.server(serverId));

	type TrafficValues = { enabled: boolean; ip_mode: string; trusted_proxies: string[] };
	const fields: Field<TrafficValues>[] = [
		{ kind: "toggle", name: "enabled", label: "Count the access log of the proxy" },
		{
			kind: "select",
			name: "ip_mode",
			label: "How a client address is kept",
			options: [
				{ value: "hashed", label: "Hashed (the default)" },
				{ value: "full", label: "Full address" },
				{ value: "off", label: "Off: count requests, keep no visitor" },
			],
		},
		{
			kind: "list",
			name: "trusted_proxies",
			label: "Trusted proxies",
			help: "One address or network (address/prefix) per line, whose X-Forwarded-For is believed. Empty trusts none.",
		},
	];

	let values = $state<TrafficValues | null>(null);
	let primed = $state(false);
	$effect(() => {
		if (settings.data && !primed) {
			primed = true;
			values = {
				enabled: settings.data.enabled,
				ip_mode: settings.data.ip_mode,
				trusted_proxies: [...settings.data.trusted_proxies],
			};
		}
	});

	const saveMut = useMutation(
		(v: TrafficValues) =>
			trafficApi.updateServer(serverId, {
				enabled: v.enabled,
				ip_mode: v.ip_mode,
				trusted_proxies: v.trusted_proxies.map((entry) => entry.trim()).filter(Boolean),
			}),
		{
			onSuccess: (saved) => {
				values = { enabled: saved.enabled, ip_mode: saved.ip_mode, trusted_proxies: [...saved.trusted_proxies] };
			},
		},
	);
</script>

<div class="flex flex-col gap-3">
	{#if settings.error}
		<p role="alert" class="text-sm text-destructive">{settings.error}</p>
	{:else if settings.data}
		<p class="text-sm text-muted-foreground">
			Analytics are {settings.data.enabled ? "on" : "off"} for this server ({settings.data.proxy_type});
			{settings.data.log_offset} bytes of its access log have been read
			{#if settings.data.collected_at} and rows were last written at {settings.data.collected_at}{/if}.
		</p>
		{#if settings.data.warning}<p role="alert" class="text-sm text-amber-600 dark:text-amber-400">{settings.data.warning}</p>{/if}
		{#if settings.data.message}<p role="status" class="text-sm text-muted-foreground">{settings.data.message}</p>{/if}
	{/if}

	{#if values}
		<ResourceForm
			class="max-w-md"
			fields={fields}
			bind:values={values}
			title="Traffic analytics"
			submitLabel="Save analytics settings"
			pending={saveMut.isPending}
			error={saveMut.error}
			fieldErrors={saveMut.fields}
			onsubmit={(v) => saveMut.mutate(v)}
		/>
	{/if}
</div>
