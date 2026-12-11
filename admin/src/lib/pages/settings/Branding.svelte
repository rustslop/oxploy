<script lang="ts">
	import { whitelabelApi, type Whitelabel } from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import { BRANDING_SLOTS, DEFAULT_BRAND_COLORS, branding, type BrandingSlot } from "$lib/stores/branding.svelte";

	// What the panel is called and how its mark looks (IAM-028): the name, three colors, and a logo
	// and a favicon uploaded in their place. The sign-in pages and the sidebar show what is saved.
	type BrandValues = {
		app_name: string;
		primary_color: string;
		secondary_color: string;
		accent_color: string;
	};
	const fields: Field<BrandValues>[] = [
		{
			kind: "text",
			name: "app_name",
			label: "Name",
			required: true,
			help: "Up to 64 characters. The sidebar, the sign-in pages and the title of the tab show it.",
		},
		{ kind: "color", name: "primary_color", label: "Primary color", help: "The mark and the name of the panel." },
		{ kind: "color", name: "secondary_color", label: "Secondary color", help: "The band beside the form of the sign-in pages." },
		{ kind: "color", name: "accent_color", label: "Accent color", help: "The slogan in that band." },
	];

	const settings = useQuery(() => whitelabelApi.get());

	function read(saved: Whitelabel): BrandValues {
		return {
			app_name: saved.app_name,
			primary_color: saved.primary_color,
			secondary_color: saved.secondary_color,
			accent_color: saved.accent_color,
		};
	}

	let values = $state<BrandValues | null>(null);
	$effect(() => {
		if (settings.data && values === null) values = read(settings.data);
	});

	function saved(stored: Whitelabel) {
		values = read(stored);
		void branding.load();
		void settings.refetch();
	}

	const save = useMutation((typed: BrandValues) => whitelabelApi.update(typed), { onSuccess: saved });
	const reset = useMutation(() => whitelabelApi.update(DEFAULT_BRAND_COLORS), { onSuccess: saved });
	const remove = useMutation((slot: BrandingSlot) => whitelabelApi.remove(slot), { onSuccess: saved });
	let confirmReset = $state(false);
	const fullReset = useMutation(() => whitelabelApi.reset(), {
		onSuccess: (stored) => {
			confirmReset = false;
			saved(stored);
		},
	});

	let files = $state<Record<BrandingSlot, File | null>>({ logo: null, favicon: null });
	const upload = useMutation((slot: BrandingSlot) => {
		const file = files[slot];
		if (!file) throw new Error(`Choose a ${slot} first.`);
		return whitelabelApi.upload(slot, file);
	}, {
		onSuccess: saved,
	});

	const slots = $derived(
		BRANDING_SLOTS.map((slot) => ({ ...slot, url: settings.data?.[slot.slot === "logo" ? "logo_url" : "favicon_url"] ?? null })),
	);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6">
			<div class="flex flex-col gap-1">
				<h1 class="text-2xl font-semibold tracking-tight">Branding</h1>
				<p class="text-sm text-muted-foreground">What the panel is called, and how its mark looks.</p>
			</div>

			{#if settings.error}
				<p role="alert" class="text-sm text-destructive">{settings.error}</p>
			{:else if values}
				<div class="flex flex-col gap-6 max-w-2xl">
					<div class="flex flex-col gap-3 rounded-xl border p-4" aria-label="Preview">
						<span class="text-xs uppercase tracking-wider text-muted-foreground">Preview</span>
						<div class="flex items-center gap-3 rounded-lg p-4" style={`background: ${values.secondary_color}`}>
							<span class="text-lg font-medium" style={`color: ${values.primary_color}`}>{values.app_name || "Oxploy"}</span>
							<span class="text-xs" style={`color: ${values.accent_color}`}>The open-source PaaS you self-host.</span>
						</div>
					</div>

					<ResourceForm
						{fields}
						bind:values={values}
						title="Name and colors"
						description="The colors are used from the first save, also when only the name changed. Before that the panel keeps its own look."
						submitLabel="Save branding"
						pending={save.isPending}
						error={save.error}
						fieldErrors={save.fields}
						onsubmit={(typed) => save.mutate(typed)}
					/>
					<div class="flex flex-wrap items-center gap-2">
						<Button variant="outline" size="sm" disabled={reset.isPending} onclick={() => reset.mutate()}>
							Reset the colors
						</Button>
						<Button variant="outline" size="sm" onclick={() => (confirmReset = true)}>
							Reset all branding
						</Button>
						<Button variant="outline" size="sm" disabled={save.isPending} onclick={() => settings.data && (values = read(settings.data))}>
							Discard the changes
						</Button>
					</div>
					{#if reset.error}
						<p role="alert" class="text-sm text-destructive">{reset.error}</p>
					{/if}

					<div class="flex flex-col gap-4">
						<h2 class="text-sm font-semibold">Logo and favicon</h2>
						{#each slots as slot (slot.slot)}
							<div class="flex flex-col gap-2">
								<Label for={`brand-${slot.slot}`}>{slot.label}</Label>
								<div class="flex flex-wrap items-center gap-3">
									{#if slot.url}
										<img
											src={`${slot.url}?v=${branding.read}`}
											alt="{slot.label} as uploaded"
											class="size-10 rounded-lg border bg-muted p-1 object-contain"
										/>
									{/if}
									<Input
										id={`brand-${slot.slot}`}
										type="file"
										class="w-64 text-sm"
										accept=".png,.svg,.ico"
										onchange={(event) => (files[slot.slot] = event.currentTarget.files?.[0] ?? null)}
									/>
									<Button
										variant="outline"
										size="sm"
										disabled={!files[slot.slot] || upload.isPending}
										onclick={() => upload.mutate(slot.slot)}
									>
										{upload.isPending ? "Uploading…" : `Upload ${slot.label.toLowerCase()}`}
									</Button>
									{#if slot.url}
										<Button variant="outline" size="sm" disabled={remove.isPending} onclick={() => remove.mutate(slot.slot)}>
											Remove {slot.label.toLowerCase()}
										</Button>
									{/if}
								</div>
								<p class="text-xs text-muted-foreground">
									A PNG, SVG or ICO of at most {slot.limit}, read from its content and not from its name. {slot.help}
								</p>
							</div>
						{/each}
						{#if upload.error}
							<p role="alert" class="text-sm text-destructive">{upload.error}</p>
						{/if}
						{#if remove.error}
							<p role="alert" class="text-sm text-destructive">{remove.error}</p>
						{/if}
					</div>

					<TypedConfirm
						open={confirmReset}
						title="Reset all branding"
						description="The name, the colors and both images go back to the panel's own look."
						expected="reset"
						confirmLabel="Reset branding"
						pending={fullReset.isPending}
						error={fullReset.error}
						onconfirm={() => fullReset.mutate()}
						onopenchange={(open) => (confirmReset = open)}
					/>
				</div>
			{:else}
				<p role="status" class="text-sm text-muted-foreground">Loading…</p>
			{/if}
		</div>
	</Card>
</div>
