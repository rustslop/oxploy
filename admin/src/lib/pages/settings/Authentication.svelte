<script lang="ts">
	import { Tabs as TabsPrimitive } from "bits-ui";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Card } from "$lib/components/ui/card";
	import MaturityLabel from "$lib/components/shared/MaturityLabel.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import OAuthProviders from "./OAuthProviders.svelte";
	import ScimProviders from "./ScimProviders.svelte";
	import SsoProviders from "./SsoProviders.svelte";
	import { mfaApi, passkeysApi, ssoApi, stepUpApi, type MfaRequirement } from "$lib/api/client";

	// How people and services get in (UI-018): single sign-on, social sign-in, the SCIM tokens of
	// identity providers, and two switches of the instance: the passkeys and the confirmation a
	// destructive action asks for (IAM-035).
	let activeTab = $state("sso");

	const tabClass =
		"inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow";
	const tabContentClass = "mt-6 flex flex-col gap-6 ring-offset-background focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2";

	const stepUp = useQuery(() => stepUpApi.settings());
	const passkeys = useQuery(() => passkeysApi.settings());
	const origins = useQuery(() => ssoApi.getTrustedOrigins());

	const mfa = useQuery(() => mfaApi.settings());
	const setMfa = useMutation((requirement: MfaRequirement) => mfaApi.setRequirement(requirement), { onSuccess: () => mfa.refetch() });
	const setStepUp = useMutation((enabled: boolean) => stepUpApi.setEnabled(enabled), { onSuccess: () => stepUp.refetch() });
	const setPasskeys = useMutation((enabled: boolean) => passkeysApi.setEnabled(enabled), { onSuccess: () => passkeys.refetch() });

	// The origins stored as trusted (IAM-019), one a line. The list is read once per answer.
	type OriginValues = { origins: string[] };
	const originFields: Field<OriginValues>[] = [
		{
			kind: "list",
			name: "origins",
			label: "Trusted origins",
			placeholder: "https://panel.example.com",
			help: "The addresses of the panel itself are always trusted on top of these, and the API refuses an empty list.",
		},
	];
	let originValues = $state<OriginValues>({ origins: [] });
	$effect(() => {
		if (origins.data) originValues = { origins: [...origins.data.origins] };
	});
	const saveOrigins = useMutation(
		(typed: OriginValues) => ssoApi.setTrustedOrigins(typed.origins.map((origin) => origin.trim())),
		{ onSuccess: () => origins.refetch() },
	);
</script>

{#snippet toggle(label: string, description: string, on: boolean, pending: boolean, onchange: (value: boolean) => void)}
		<div class="flex items-center justify-between gap-4 rounded-xl border p-4">
			<div class="flex flex-col">
				<span class="text-sm font-medium">{label}</span>
				<span class="text-xs text-muted-foreground mt-0.5">{description}</span>
			</div>
			<button
				type="button"
				role="switch"
				aria-checked={on}
				aria-label={label}
				disabled={pending}
				class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors {on ? 'bg-primary' : 'bg-input'}"
				onclick={() => onchange(!on)}
			>
				<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg transition-transform {on ? 'translate-x-4' : 'translate-x-0'}"></span>
			</button>
		</div>
	{/snippet}

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6">
			<div class="flex items-start justify-between gap-4">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">Authentication</h1>
					<p class="text-sm text-muted-foreground">How people and their identity providers get in.</p>
				</div>
				<MaturityLabel feature="identity" />
			</div>

			<TabsPrimitive.Root value={activeTab} onValueChange={(value: string) => (activeTab = value)}>
				<TabsPrimitive.List class="inline-flex h-9 items-center justify-center rounded-lg bg-muted p-1 text-muted-foreground">
					<TabsPrimitive.Trigger value="sso" class={tabClass}>SSO</TabsPrimitive.Trigger>
					<TabsPrimitive.Trigger value="oauth" class={tabClass}>Social sign-in</TabsPrimitive.Trigger>
					<TabsPrimitive.Trigger value="scim" class={tabClass}>SCIM</TabsPrimitive.Trigger>
					<TabsPrimitive.Trigger value="settings" class={tabClass}>Settings</TabsPrimitive.Trigger>
				</TabsPrimitive.List>

				<TabsPrimitive.Content value="sso" class={tabContentClass}>
					<SsoProviders />
				</TabsPrimitive.Content>

				<TabsPrimitive.Content value="oauth" class={tabContentClass}>
					<OAuthProviders />
				</TabsPrimitive.Content>

				<TabsPrimitive.Content value="scim" class={tabContentClass}>
					<ScimProviders />
				</TabsPrimitive.Content>

				<TabsPrimitive.Content value="settings" class={tabContentClass}>
	
					{#if mfa.data}
						<label class="flex flex-col gap-2 rounded-xl border p-4">
							<span class="text-sm font-semibold">Require a second factor</span>
							<span class="text-sm text-muted-foreground">
								People it applies to who have none can only set one up until they do. Set up your own first.
							</span>
							<select
								class="h-9 w-fit rounded-md border bg-background px-3 text-sm"
								value={mfa.data.requirement}
								disabled={setMfa.isPending}
								onchange={(event) => setMfa.mutate(event.currentTarget.value as MfaRequirement)}
							>
								<option value="off">Off</option>
								<option value="admins">Administrators</option>
								<option value="everyone">Everybody</option>
							</select>
						</label>
						{#if setMfa.error}
							<p role="alert" class="text-sm text-destructive">{setMfa.error}</p>
						{/if}
					{:else if mfa.error}
						<p role="alert" class="text-sm text-destructive">{mfa.error}</p>
					{/if}

					{#if stepUp.data}
						{@render toggle(
							"Confirm again before a destructive action",
							"Every deletion and every cleaning action asks for the password or a 2FA code, and the confirmation lasts five minutes.",
							stepUp.data.enabled,
							setStepUp.isPending,
							(value) => setStepUp.mutate(value),
						)}
						{#if setStepUp.error}
							<p role="alert" class="text-sm text-destructive">{setStepUp.error}</p>
						{/if}
					{:else if stepUp.error}
						<p role="alert" class="text-sm text-destructive">{stepUp.error}</p>
					{/if}

					{#if passkeys.data}
						{@render toggle(
							"Passkeys",
							"Let people add a passkey to their account and sign in with it.",
							passkeys.data.enabled,
							setPasskeys.isPending,
							(value) => setPasskeys.mutate(value),
						)}
						{#if setPasskeys.error}
							<p role="alert" class="text-sm text-destructive">{setPasskeys.error}</p>
						{/if}
					{:else if passkeys.error}
						<p role="alert" class="text-sm text-destructive">{passkeys.error}</p>
					{/if}

					{#if origins.error}
						<p role="alert" class="text-sm text-destructive">{origins.error}</p>
					{:else if origins.data}
						<ResourceForm
							fields={originFields}
							bind:values={originValues}
							title="Trusted origins"
							submitLabel="Save"
							pending={saveOrigins.isPending}
							error={saveOrigins.error}
							fieldErrors={saveOrigins.fields}
							onsubmit={(typed) => saveOrigins.mutate(typed)}
						/>
					{/if}
				</TabsPrimitive.Content>
			</TabsPrimitive.Root>
		</div>
	</Card>
</div>
