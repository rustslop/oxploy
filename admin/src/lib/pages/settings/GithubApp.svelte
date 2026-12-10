<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import { gitProvidersApi, type GitProvider } from "$lib/api/client";

	// The GitHub App of one GitHub provider: whether it has one, what it may do, and the manifest
	// flow that makes one (GIT-010). Only the member who made the provider, or an admin, may start it.
	let { provider }: { provider: GitProvider } = $props();

	const permissions = useQuery(() => gitProvidersApi.appPermissions(provider.id));

	let createOpen = $state(false);
	type Start = { name: string; github_url: string };
	const empty: Start = { name: "", github_url: "" };
	let start = $state<Start>({ ...empty });
	const startFields = $derived<Field<Start>[]>([
		{
			kind: "text",
			name: "name",
			label: "Name of the GitHub App",
			placeholder: provider.name,
			help: "Up to 30 characters, as GitHub shows it. Empty is the name of the provider.",
		},
		{
			kind: "text",
			name: "github_url",
			label: "API of a GitHub Enterprise Server",
			placeholder: "https://github.example.com/api/v3",
			help: "Empty is GitHub's own.",
		},
	]);
	const startMut = useMutation(
		(_v: void) =>
			gitProvidersApi.startManifest(provider.id, {
				...(start.name.trim() ? { name: start.name.trim() } : {}),
				...(start.github_url.trim() ? { github_url: start.github_url.trim() } : {}),
			}),
		{
			// GitHub takes the manifest as a form the browser posts to its page, which sends the
			// browser back to the panel when the App is made.
			onSuccess: (answer) => {
				const form = document.createElement("form");
				form.method = "POST";
				form.action = answer.url;
				const manifest = document.createElement("input");
				manifest.type = "hidden";
				manifest.name = "manifest";
				manifest.value = JSON.stringify(answer.manifest);
				form.append(manifest);
				document.body.append(form);
				form.submit();
			},
		},
	);

	const installMut = useMutation(
		(_v: void) => gitProvidersApi.manifestInstallUrl(provider.id),
		{
			// GitHub asks on which account the App is installed, then sends the browser back to the panel.
			onSuccess: (answer) => {
				window.location.assign(answer.install_url);
			},
		},
	);
</script>

<div class="flex flex-col gap-3 rounded-lg border p-4" aria-label="GitHub App of {provider.name}">
	<h2 class="text-sm font-semibold">GitHub App of {provider.name}</h2>
	{#if permissions.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if permissions.error}
		<p role="alert" class="text-sm text-destructive">{permissions.error}</p>
	{:else if permissions.data}
		{#if permissions.data.app_id === null || permissions.data.app_id === undefined}
			<p class="text-sm text-muted-foreground">This provider has no GitHub App yet.</p>
			<Button size="sm" onclick={() => (createOpen = true)}>Create GitHub App</Button>
		{:else}
			<p class="text-sm">
				GitHub App <span class="font-medium">{permissions.data.app_id}</span>
				{#if permissions.data.synced_at}
					<span class="text-muted-foreground">· what it may do was last read {new Date(permissions.data.synced_at).toLocaleString()}</span>
				{/if}
			</p>
			{#if permissions.data.error}
				<p role="alert" class="text-sm text-destructive">{permissions.data.error}</p>
			{/if}
			{#if permissions.data.missing_permissions && permissions.data.missing_permissions.length > 0}
				<p role="alert" class="text-sm text-amber-600 dark:text-amber-400">
					The App lacks {permissions.data.missing_permissions.join(", ")}. Ask for them on the page of the App at GitHub.
				</p>
			{/if}
			<p class="text-sm text-muted-foreground">
				The App deploys nothing until it is installed on the account that holds the repositories.
			</p>
			<Button variant="outline" size="sm" disabled={installMut.isPending} onclick={() => installMut.mutate()}>
				{installMut.isPending ? "Opening GitHub…" : "Install or update the App on GitHub"}
			</Button>
			{#if installMut.error}
				<p role="alert" class="text-sm text-destructive">{installMut.error}</p>
			{/if}
		{/if}
	{/if}
</div>

<Dialog open={createOpen} onOpenChange={(open) => (createOpen = open)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Create a GitHub App for {provider.name}</DialogTitle>
			<DialogDescription>
				GitHub opens with the App filled in. Once it is made, GitHub sends the browser back to the panel, which keeps its
				credentials and says where to install it; come back here to install it later.
			</DialogDescription>
		</DialogHeader>
		<ResourceForm
			fields={startFields}
			bind:values={start}
			submitLabel="Continue to GitHub"
			pendingLabel="Opening GitHub…"
			pending={startMut.isPending}
			error={startMut.error}
			fieldErrors={startMut.fields}
			onsubmit={() => startMut.mutate()}
		/>
	</DialogContent>
</Dialog>
