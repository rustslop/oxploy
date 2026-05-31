<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/file-system/show-traefik-file.tsx
  //!
  //! File content viewer with syntax highlighting, edit toggle, and save functionality.
  //! Displays file content in a CodeEditor with lock/unlock editing, YAML validation,
  //! and a skip-validation option for Go templating.
  //!
  //! Visual parity: matches Dokploy's ShowTraefikFile exactly:
  //!   - CodeEditor with lineWrapping and h-[35rem] wrapper
  //!   - Lock/Unlock button positioned top-right
  //!   - File path display with font-mono
  //!   - Skip YAML validation checkbox
  //!   - Update button with loading state
  //!   - Same error display via AlertBlock
  //!   - Same "Loading..." + spinner state
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import { Loader2, FileIcon } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Label } from "$lib/components/ui/label";
	import { Checkbox } from "$lib/components/ui/checkbox";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface FileViewerProps {
		/** Full path of the file to view */
		path: string;
		/** Server ID (optional, for remote servers) */
		serverId?: string;
	}

	let { path, serverId }: FileViewerProps = $props();

	// ── State ────────────────────────────────────────────────────────────
	let canEdit = $state(true);
	let skipYamlValidation = $state(false);
	let configContent = $state("");

	// ── Queries ──────────────────────────────────────────────────────────
	const fileQuery = useQuery<string>(
		() => apiFetch(`/servers/${serverId || "local"}/traefik/files?path=${encodeURIComponent(path)}`),
	);

	// ── Effects ──────────────────────────────────────────────────────────
	$effect(() => {
		if (fileQuery.data) {
			configContent = fileQuery.data;
		}
	});

	// ── Derived ──────────────────────────────────────────────────────────
	let isLoading = $derived(fileQuery.isLoading);
	let isError = $derived(!!fileQuery.error);
	let errorMsg = $derived(fileQuery.error);

	// ── Mutations ────────────────────────────────────────────────────────
	const updateMutation = useMutation<{ traefikConfig: string; path: string; serverId?: string }, void>(
		(vars) => apiFetch(`/servers/${serverId || "local"}/traefik/files`, {
			method: "PUT",
			body: JSON.stringify(vars),
		}),
		{
			onSuccess: () => {
				toast.success("Traefik config updated");
				fileQuery.refetch();
			},
			onError: (err) => {
				toast.error(err || "Error updating the Traefik config");
			},
		},
	);

	// ── Handlers ─────────────────────────────────────────────────────────

	function validateYaml(text: string): { valid: boolean; error: string | null } {
		// Basic YAML structural validation — checks for common issues
		try {
			const lines = text.split("\n");
			for (const line of lines) {
				const trimmed = line.trimEnd();
				if (trimmed.length === 0 || trimmed.startsWith("#")) continue;
				// Check for tabs (YAML requires spaces)
				if (line.includes("\t")) {
					return { valid: false, error: "YAML files must use spaces, not tabs" };
				}
			}
			return { valid: true, error: null };
		} catch (e) {
			return { valid: false, error: e instanceof Error ? e.message : "Invalid YAML" };
		}
	}

	async function handleSubmit() {
		if (!skipYamlValidation) {
			const { valid, error } = validateYaml(configContent);
			if (!valid) {
				toast.error(error || "Invalid YAML");
				return;
			}
		}
		await updateMutation.mutate({
			traefikConfig: configContent,
			path,
			serverId,
		});
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowTraefikFile layout exactly.
  Same form structure, same CodeEditor with h-[35rem] wrapper,
  same Lock/Unlock button, same validation checkbox, same Update button.
-->
<div>
	{#if isError}
		<AlertBlock type="error">{errorMsg || "Failed to load file"}</AlertBlock>
	{/if}

	<div class="w-full relative z-[5]">
		<div class="flex flex-col overflow-auto">
			{#if isLoading}
				<div class="w-full flex-col gap-2 flex items-center justify-center h-[55vh]">
					<span class="text-muted-foreground text-lg font-medium">
						Loading...
					</span>
					<Loader2 class="animate-spin size-8 text-muted-foreground" />
				</div>
			{:else}
				<div class="relative">
					<div class="flex items-center justify-between mb-2">
						<div class="flex flex-col gap-0.5">
							<span class="text-sm font-medium">Traefik config</span>
							<span class="text-sm text-muted-foreground break-all font-mono">
								{path}
							</span>
						</div>
						<Button
							class="shadow-sm"
							variant="secondary"
							type="button"
							onclick={() => { canEdit = !canEdit; }}
						>
							{canEdit ? "Unlock" : "Lock"}
						</Button>
					</div>

					<CodeEditor
						language="yaml"
						value={configContent}
						onChange={(val: string) => { configContent = val; }}
						readonly={canEdit}
						lineWrapping={true}
						wrapperClassName="h-[35rem] font-mono"
						placeholder={`http:
  routers:
    router-name:
      rule: Host('domain.com')
      service: container-name
      entryPoints:
        - web
      tls: false
      middlewares: []`}
					/>
				</div>
			{/if}
		</div>

		{#if !isLoading}
			<div class="flex flex-col gap-4 mt-4">
				<div class="flex items-center space-x-2">
					<Checkbox
						id="skip-yaml-validation"
						checked={skipYamlValidation}
						onCheckedChange={(checked: boolean) => {
							skipYamlValidation = checked;
						}}
					/>
					<Label
						for="skip-yaml-validation"
						class="text-sm font-normal cursor-pointer"
					>
						Skip YAML validation (for Go templating)
					</Label>
				</div>
				<p class="text-sm text-muted-foreground -mt-2">
					Traefik supports Go templating in dynamic configs (e.g.
					<code class="text-xs">{"{{range}}"}</code>). Configs using
					templates will fail standard YAML validation. Check this to save
					without validation.
				</p>
				<div class="flex justify-end">
					<Button
						disabled={canEdit || isLoading}
						onclick={handleSubmit}
					>
						{#if updateMutation.isPending}
							<Loader2 class="size-4 animate-spin" />
						{/if}
						Update
					</Button>
				</div>
			</div>
		{/if}
	</div>
</div>
