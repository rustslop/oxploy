<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/preview-deployments/show-preview-settings.tsx

  Dialog for configuring preview deployment settings: wildcard domain, port,
  preview limit, HTTPS, certificate type, environment variables, build args,
  preview labels filter, collaborator permissions, and enable/disable toggle.
  Visual parity: matches Dokploy's ShowPreviewSettings exactly — same Dialog
  with sm:max-w-5xl, same two-column form grid, same Switch toggles with
  bordered card layout, same label badge input with Enter-to-add, same
  Tailwind classes throughout.

  Props:
    applicationId — the application to configure preview settings for
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import Settings2 from "@lucide/svelte/icons/settings-2";
	import HelpCircle from "@lucide/svelte/icons/help-circle";
	import Plus from "@lucide/svelte/icons/plus";
	import X from "@lucide/svelte/icons/x";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { Switch } from "$lib/components/ui/switch";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import { Badge } from "$lib/components/ui/badge";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { useApplication, useUpdateApplication } from "$lib/api/queries/applications";

	// ── Types ────────────────────────────────────────────────────────────

	export interface PreviewConfigProps {
		/** Application ID to configure preview settings for */
		applicationId: string;
	}

	let { applicationId }: PreviewConfigProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let open = $state(false);
	let isPending = $state(false);

	// Form fields
	let wildcardDomain = $state("*.sslip.io");
	let previewPath = $state("/");
	let port = $state("3000");
	let previewLimit = $state("3");
	let previewLabels = $state<string[]>([]);
	let previewHttps = $state(false);
	let previewCertificateType = $state("none");
	let previewCustomCertResolver = $state("");
	let previewRequireCollaboratorPermissions = $state(true);
	let isEnabled = $state(false);

	// Environment / build fields
	let envText = $state("");
	let buildArgsText = $state("");
	let buildSecretsText = $state("");

	// Validation
	let wildcardDomainError = $state("");
	let portError = $state("");
	let certResolverError = $state("");

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, refetch } = useApplication(applicationId);
	const updateMutation = useUpdateApplication();

	// ── Derived ──────────────────────────────────────────────────────────

	let isTraefikMeDomain = $derived(
		wildcardDomain.includes("sslip.io"),
	);

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data) {
			// Application type from API may carry preview fields dynamically
			// eslint-disable-next-line @typescript-eslint/no-explicit-any
			const app = data as any;
			wildcardDomain = (app.preview_wildcard as string) || "*.sslip.io";
			previewPath = (app.preview_path as string) || "/";
			port = String((app.preview_port as number) ?? 3000);
			previewLimit = String((app.preview_limit as number) ?? 3);
			previewLabels = (app.preview_labels as string[]) || [];
			previewHttps = (app.preview_https as boolean) || false;
			previewCertificateType = (app.preview_certificate_type as string) || "none";
			previewCustomCertResolver = (app.preview_custom_cert_resolver as string) || "";
			previewRequireCollaboratorPermissions =
				(app.preview_require_collaborator_permissions as boolean) ?? true;
			envText = (app.preview_env as string) || "";
			buildArgsText = (app.preview_build_args as string) || "";
			buildSecretsText = (app.preview_build_secrets as string) || "";
			isEnabled = (app.is_preview_deployments_active as boolean) || false;
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function addLabel(value: string) {
		const trimmed = value.trim();
		if (trimmed && !previewLabels.includes(trimmed)) {
			previewLabels = [...previewLabels, trimmed];
		}
	}

	function removeLabel(index: number) {
		previewLabels = previewLabels.filter((_, i) => i !== index);
	}

	function handleLabelKeydown(event: KeyboardEvent) {
		if (event.key === "Enter") {
			event.preventDefault();
			const input = event.currentTarget as HTMLInputElement;
			addLabel(input.value);
			input.value = "";
		}
	}

	function handleAddLabelClick() {
		const input = document.querySelector<HTMLInputElement>(
			'input[placeholder="Enter a label (e.g. enhancements, needs-review)"]',
		);
		if (input) {
			addLabel(input.value);
			input.value = "";
		}
	}

	function validate(): boolean {
		let valid = true;
		wildcardDomainError = "";
		portError = "";
		certResolverError = "";

		if (!wildcardDomain.trim()) {
			wildcardDomainError = "Wildcard domain is required";
			valid = false;
		}

		const portNum = Number(port);
		if (isNaN(portNum) || portNum < 1 || portNum > 65535) {
			portError = "Port must be between 1 and 65535";
			valid = false;
		}

		if (previewCertificateType === "custom" && !previewCustomCertResolver.trim()) {
			certResolverError = "Required";
			valid = false;
		}

		return valid;
	}

	async function handleSubmit() {
		if (!validate()) return;

		isPending = true;
		try {
			await updateMutation.mutate({
				id: applicationId,
				preview_env: envText,
				preview_build_args: buildArgsText,
				preview_build_secrets: buildSecretsText,
				preview_wildcard: wildcardDomain,
				preview_port: Number(port),
				preview_labels: previewLabels,
				preview_limit: Number(previewLimit),
				preview_https: previewHttps,
				preview_path: previewPath,
				preview_certificate_type: previewCertificateType,
				preview_custom_cert_resolver: previewCustomCertResolver || null,
				preview_require_collaborator_permissions: previewRequireCollaboratorPermissions,
			} as Parameters<typeof updateMutation.mutate>[0]);
			toast.success("Preview Deployments settings updated");
		} catch (e: unknown) {
			const msg = e instanceof Error ? e.message : String(e);
			toast.error(msg);
		} finally {
			isPending = false;
		}
	}

	async function handleTogglePreview(checked: boolean) {
		try {
			await updateMutation.mutate({
				id: applicationId,
				is_preview_deployments_active: checked,
			} as Parameters<typeof updateMutation.mutate>[0]);
			isEnabled = checked;
			refetch();
			toast.success(
				checked
					? "Preview deployments enabled"
					: "Preview deployments disabled",
			);
		} catch (e: unknown) {
			const msg = e instanceof Error ? e.message : String(e);
			toast.error(msg);
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowPreviewSettings dialog exactly.
  Dialog with sm:max-w-5xl, same grid gap-4 layout, same form fields order:
  wildcardDomain > previewPath > port > previewLabels > previewLimit >
  previewHttps toggle > certificateType > enable toggle > collaborator toggle >
  env textarea > buildArgs textarea > buildSecrets textarea.
-->
<Dialog bind:open>
	<DialogTrigger>
		<Button variant="outline" class="gap-2">
			<Settings2 class="size-4" />
			Configure
		</Button>
	</DialogTrigger>
	<DialogContent class="sm:max-w-5xl w-full">
		<DialogHeader>
			<DialogTitle>Preview Deployment Settings</DialogTitle>
			<DialogDescription>
				Adjust the settings for preview deployments of this application,
				including environment variables, build options, and deployment rules.
			</DialogDescription>
		</DialogHeader>

		<div class="grid gap-4">
			{#if isTraefikMeDomain}
				<AlertBlock type="info">
					<strong>Note:</strong> sslip.io is a public HTTP service and
					does not support SSL/HTTPS. HTTPS and certificate options will
					not have any effect.
				</AlertBlock>
			{/if}

			<form
				id="preview-settings-form"
				onsubmit={(e) => { e.preventDefault(); handleSubmit(); }}
				class="grid w-full gap-4"
			>
				<div class="grid gap-4 lg:grid-cols-2">
					<!-- Wildcard Domain -->
					<div class="flex flex-col gap-2">
						<label for="preview-wildcard" class="text-sm font-medium leading-none">
							Wildcard Domain
						</label>
						<Input
							id="preview-wildcard"
							placeholder="*.sslip.io"
							bind:value={wildcardDomain}
							aria-invalid={!!wildcardDomainError || undefined}
						/>
						{#if wildcardDomainError}
							<p class="text-sm font-medium text-destructive">{wildcardDomainError}</p>
						{/if}
					</div>

					<!-- Preview Path -->
					<div class="flex flex-col gap-2">
						<label for="preview-path" class="text-sm font-medium leading-none">
							Preview Path
						</label>
						<Input
							id="preview-path"
							placeholder="/"
							bind:value={previewPath}
						/>
					</div>

					<!-- Port -->
					<div class="flex flex-col gap-2">
						<label for="preview-port" class="text-sm font-medium leading-none">
							Port
						</label>
						<Input
							id="preview-port"
							type="number"
							placeholder="3000"
							bind:value={port}
							aria-invalid={!!portError || undefined}
						/>
						{#if portError}
							<p class="text-sm font-medium text-destructive">{portError}</p>
						{/if}
					</div>

					<!-- Preview Labels -->
					<div class="flex flex-col gap-2 lg:col-span-2">
						<div class="flex items-center gap-2">
							<span class="text-sm font-medium leading-none">
								Preview Labels
							</span>
							<TooltipProvider>
								<Tooltip>
									<TooltipTrigger>
										<HelpCircle class="size-4 text-muted-foreground hover:text-foreground transition-colors cursor-pointer" />
									</TooltipTrigger>
									<TooltipContent>
										<p>
											Add labels that will trigger a preview deployment
											for a pull request. If no labels are specified, all
											pull requests will trigger a preview deployment.
										</p>
									</TooltipContent>
								</Tooltip>
							</TooltipProvider>
						</div>
						<div class="flex flex-wrap gap-2 mb-2">
							{#each previewLabels as label, index (index)}
								<Badge variant="secondary" class="flex items-center gap-1">
									{label}
									<X
										class="size-3 cursor-pointer hover:text-destructive"
										onclick={() => removeLabel(index)}
									/>
								</Badge>
							{/each}
						</div>
						<div class="flex gap-2">
							<Input
								placeholder="Enter a label (e.g. enhancements, needs-review)"
								onkeydown={handleLabelKeydown}
							/>
							<Button
								type="button"
								variant="outline"
								size="icon"
								onclick={handleAddLabelClick}
							>
								<Plus class="size-4" />
							</Button>
						</div>
					</div>

					<!-- Preview Limit -->
					<div class="flex flex-col gap-2">
						<label for="preview-limit" class="text-sm font-medium leading-none">
							Preview Limit
						</label>
						<Input
							id="preview-limit"
							type="number"
							placeholder="3"
							bind:value={previewLimit}
						/>
					</div>

					<!-- HTTPS toggle -->
					<div class="flex flex-row items-center justify-between p-3 mt-4 border rounded-lg shadow-sm">
						<div class="space-y-0.5">
							<label for="preview-https" class="text-sm font-medium leading-none">
								HTTPS
							</label>
							<p class="text-sm text-muted-foreground">
								Automatically provision SSL Certificate.
							</p>
						</div>
						<Switch
							id="preview-https"
							checked={previewHttps}
							onCheckedChange={(checked: boolean) => {
								previewHttps = checked;
								if (!checked) {
									previewCertificateType = "none";
									previewCustomCertResolver = "";
								}
							}}
						/>
					</div>

					<!-- Certificate Provider (visible when HTTPS enabled) -->
					{#if previewHttps}
						<div class="flex flex-col gap-2">
							<label for="preview-cert-type" class="text-sm font-medium leading-none">
								Certificate Provider
							</label>
							<!-- Native select to avoid bits-ui Select type conflicts -->
							<select
								id="preview-cert-type"
								class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
								bind:value={previewCertificateType}
								onchange={() => {
									if (previewCertificateType !== "custom") {
										previewCustomCertResolver = "";
									}
								}}
							>
								<option value="none">None</option>
								<option value="letsencrypt">Let's Encrypt</option>
								<option value="custom">Custom</option>
							</select>
						</div>
					{/if}

					{#if previewCertificateType === "custom"}
						<div class="flex flex-col gap-2">
							<label for="preview-cert-resolver" class="text-sm font-medium leading-none">
								Custom Certificate Resolver
							</label>
							<Input
								id="preview-cert-resolver"
								placeholder="my-custom-resolver"
								bind:value={previewCustomCertResolver}
							/>
							{#if certResolverError}
								<p class="text-sm font-medium text-destructive">{certResolverError}</p>
							{/if}
						</div>
					{/if}
				</div>

				<!-- Enable preview deployments toggle -->
				<div class="grid gap-4 lg:grid-cols-2">
					<div class="flex flex-row items-center justify-between rounded-lg border p-4 col-span-2">
						<div class="space-y-0.5">
							<label for="preview-enable" class="text-base font-medium">
								Enable preview deployments
							</label>
							<p class="text-sm text-muted-foreground">
								Enable or disable preview deployments for this application.
							</p>
						</div>
						<Switch
							id="preview-enable"
							checked={isEnabled}
							onCheckedChange={handleTogglePreview}
						/>
					</div>
				</div>

				<!-- Require collaborator permissions toggle -->
				<div class="grid gap-4 lg:grid-cols-2">
					<div class="flex flex-row items-center justify-between p-3 mt-4 border rounded-lg shadow-sm col-span-2">
						<div class="space-y-0.5">
							<label for="preview-collab" class="text-sm font-medium">
								Require Collaborator Permissions
							</label>
							<p class="text-sm text-muted-foreground">
								Require collaborator permissions for preview deployments. Valid roles:
							</p>
							<ul class="text-sm text-muted-foreground list-disc list-inside">
								<li>Admin</li>
								<li>Maintain</li>
								<li>Write</li>
							</ul>
						</div>
						<Switch
							id="preview-collab"
							checked={previewRequireCollaboratorPermissions}
							onCheckedChange={(checked: boolean) => {
								previewRequireCollaboratorPermissions = checked;
							}}
						/>
					</div>
				</div>

				<!-- Environment Settings -->
				<div class="flex flex-col gap-2">
					<label for="preview-env" class="text-sm font-medium leading-none">
						Environment Settings
					</label>
					<p class="text-sm text-muted-foreground">
						You can add environment variables to your resource.
					</p>
					<textarea
						id="preview-env"
						class="flex min-h-[120px] w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 resize-none"
						placeholder={"NODE_ENV=production\nPORT=3000"}
						bind:value={envText}
					></textarea>
				</div>

				<!-- Build-time Arguments (only for dockerfile build type) -->
				{#if data?.build_type === "dockerfile"}
					<div class="flex flex-col gap-2">
						<label for="preview-build-args" class="text-sm font-medium leading-none">
							Build-time Arguments
						</label>
						<p class="text-sm text-muted-foreground">
							Arguments are available only at build-time. See
							<a
								class="text-primary hover:underline"
								href="https://docs.docker.com/build/building/variables/"
								target="_blank"
								rel="noopener noreferrer"
							>
								documentation here
							</a>.
						</p>
						<textarea
							id="preview-build-args"
							class="flex min-h-[80px] w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 resize-none"
							placeholder="NPM_TOKEN=xyz"
							bind:value={buildArgsText}
						></textarea>
					</div>

					<!-- Build-time Secrets -->
					<div class="flex flex-col gap-2">
						<label for="preview-build-secrets" class="text-sm font-medium leading-none">
							Build-time Secrets
						</label>
						<p class="text-sm text-muted-foreground">
							Secrets are specially designed for sensitive information
							and are only available at build-time. See
							<a
								class="text-primary hover:underline"
								href="https://docs.docker.com/build/building/secrets/"
								target="_blank"
								rel="noopener noreferrer"
							>
								documentation here
							</a>.
						</p>
						<textarea
							id="preview-build-secrets"
							class="flex min-h-[80px] w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50 resize-none"
							placeholder="NPM_TOKEN=xyz"
							bind:value={buildSecretsText}
						></textarea>
					</div>
				{/if}
			</form>
		</div>

		<DialogFooter>
			<Button
				variant="secondary"
				onclick={() => { open = false; }}
			>
				Cancel
			</Button>
			<Button
				form="preview-settings-form"
				type="submit"
				disabled={isPending}
				onclick={handleSubmit}
			>
				{#if isPending}
					<span class="size-4 animate-spin rounded-full border-2 border-current border-t-transparent"></span>
				{/if}
				Save
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
