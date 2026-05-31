<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/domains/handle-domain.tsx

  Add/Edit domain dialog form with DNS record fields.
  Visual parity: matches Dokploy's AddDomain component exactly — same Dialog
  structure with sm:max-w-2xl, same form layout with host input + generate button,
  same path/internalPath/port fields, same HTTPS toggle with certificate selector,
  same stripPath and customEntrypoint toggles, same middlewares tag input,
  same AlertBlock info for compose services, same Tailwind classes throughout.

  Usage:
    <DomainForm
      id={applicationId}
      type="application"
    >
      <Button><Globe /> Add Domain</Button>
    </DomainForm>

    <DomainForm
      id={applicationId}
      type="application"
      domainId={existingDomainId}
    >
      <Button variant="ghost" size="icon"><PenBox /></Button>
    </DomainForm>
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Globe from "@lucide/svelte/icons/globe";
	import Dices from "@lucide/svelte/icons/dices";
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
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import { Badge } from "$lib/components/ui/badge";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { domainsApi, type Domain } from "$lib/api/client";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export type DomainFormType = "application" | "compose";

	export interface DomainFormProps {
		/** Application or compose ID */
		id: string;
		/** Whether this is for an application or compose service */
		type: DomainFormType;
		/** Existing domain ID for edit mode (empty = create mode) */
		domainId?: string;
		/** Trigger element — renders as the dialog trigger */
		children: Snippet;
	}

	let {
		id,
		type,
		domainId = "",
		children,
	}: DomainFormProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let open = $state(false);
	let isPending = $state(false);
	let isError = $state(false);
	let errorMessage = $state("");

	// Form fields
	let host = $state("");
	let path = $state("");
	let internalPath = $state("");
	let stripPath = $state(false);
	let port = $state("");
	let useCustomEntrypoint = $state(false);
	let customEntrypoint = $state("");
	let https = $state(false);
	let certificateType = $state("");
	let customCertResolver = $state("");
	let serviceName = $state("");
	let middlewares = $state<string[]>([]);

	// Validation
	let hostError = $state("");
	let portError = $state("");
	let certificateTypeError = $state("");
	let customCertResolverError = $state("");

	// ── Derived ──────────────────────────────────────────────────────────

	let isEditMode = $derived(!!domainId);
	let isTraefikMeDomain = $derived(host.includes("sslip.io"));

	let dialogTitle = $derived(isEditMode ? "Domain" : "Domain");
	let dialogDescription = $derived(
		isEditMode
			? "In this section you can edit a domain"
			: "In this section you can add domains",
	);
	let submitLabel = $derived(isEditMode ? "Update" : "Create");
	let successMessage = $derived(isEditMode ? "Domain Updated" : "Domain Created");
	let errorMessageText = $derived(isEditMode ? "Error updating the domain" : "Error creating the domain");

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (open && domainId) {
			loadDomain();
		}
		if (!open) {
			resetForm();
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function loadDomain() {
		try {
			const allDomains = await domainsApi.listByApp(id);
			const existing = allDomains?.find((d: Domain) => d.id === domainId);
			if (existing) {
				host = existing.host || "";
				path = existing.path || "";
				port = String(existing.port || "");
				https = existing.https || false;
				certificateType = existing.certificate_type || "";
			}
		} catch {
			// Silently fail — form stays empty
		}
	}

	function resetForm() {
		host = "";
		path = "";
		internalPath = "";
		stripPath = false;
		port = "";
		useCustomEntrypoint = false;
		customEntrypoint = "";
		https = false;
		certificateType = "";
		customCertResolver = "";
		serviceName = "";
		middlewares = [];
		hostError = "";
		portError = "";
		certificateTypeError = "";
		customCertResolverError = "";
		isError = false;
		errorMessage = "";
	}

	function validate(): boolean {
		let valid = true;
		hostError = "";
		portError = "";
		certificateTypeError = "";
		customCertResolverError = "";

		if (!host.trim()) {
			hostError = "Add a hostname";
			valid = false;
		} else if (host !== host.trim()) {
			hostError = "Domain name cannot have leading or trailing spaces";
			valid = false;
		}

		if (port) {
			const portNum = Number(port);
			if (isNaN(portNum) || portNum < 1 || portNum > 65535) {
				portError = "Port must be between 1 and 65535";
				valid = false;
			}
		}

		if (https && !certificateType) {
			certificateTypeError = "Required";
			valid = false;
		}

		if (certificateType === "custom" && !customCertResolver) {
			customCertResolverError = "Required";
			valid = false;
		}

		return valid;
	}

	async function handleSubmit() {
		if (!validate()) return;

		isPending = true;
		isError = false;
		errorMessage = "";

		try {
			const body: Record<string, unknown> = {
				host: host.trim(),
				path: path || null,
				port: port ? Number(port) : null,
				https,
				certificate_type: certificateType || null,
				internal_path: internalPath || null,
				strip_path: stripPath,
				custom_entrypoint: useCustomEntrypoint ? customEntrypoint : null,
				service_name: serviceName || null,
				middlewares,
			};

			if (type === "application") {
				body.application_id = id;
			} else {
				body.compose_id = id;
			}

			if (isEditMode && domainId) {
				await domainsApi.update(domainId, body);
			} else {
				await domainsApi.create(body as Parameters<typeof domainsApi.create>[0]);
			}

			toast.success(successMessage);
			open = false;
		} catch (e: unknown) {
			const msg = e instanceof Error ? e.message : String(e);
			isError = true;
			errorMessage = msg;
			toast.error(errorMessageText);
		} finally {
			isPending = false;
		}
	}

	function addMiddleware(value: string) {
		const trimmed = value.trim();
		if (trimmed && !middlewares.includes(trimmed)) {
			middlewares = [...middlewares, trimmed];
		}
	}

	function removeMiddleware(index: number) {
		middlewares = middlewares.filter((_, i) => i !== index);
	}

	function handleMiddlewareKeydown(event: KeyboardEvent) {
		if (event.key === "Enter") {
			event.preventDefault();
			const input = event.currentTarget as HTMLInputElement;
			addMiddleware(input.value);
			input.value = "";
		}
	}

	function handleAddMiddlewareClick() {
		const input = document.querySelector<HTMLInputElement>(
			'input[placeholder="e.g., rate-limit@file, auth@file"]',
		);
		if (input) {
			addMiddleware(input.value);
			input.value = "";
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's AddDomain dialog exactly.
  Dialog with sm:max-w-2xl, grid w-full gap-8 form layout,
  same field order: host > path > internalPath > stripPath > port >
  useCustomEntrypoint > https > certificateType > middlewares.
-->
<Dialog bind:open>
	<DialogTrigger>
		{@render children()}
	</DialogTrigger>
	<DialogContent class="sm:max-w-2xl">
		<DialogHeader>
			<DialogTitle>{dialogTitle}</DialogTitle>
			<DialogDescription>{dialogDescription}</DialogDescription>
		</DialogHeader>

		{#if isError}
			<AlertBlock type="error">{errorMessage}</AlertBlock>
		{/if}

		{#if type === "compose"}
			<AlertBlock type="info" class="mb-4">
				Whenever you make changes to domains, remember to redeploy your
				compose to apply the changes.
			</AlertBlock>
		{/if}

		<form
			id="domain-form"
			onsubmit={(e) => { e.preventDefault(); handleSubmit(); }}
			class="grid w-full gap-8"
		>
			<div class="flex flex-col gap-4">
				{#if type === "compose"}
					<!-- Service Name (compose only) -->
					<div class="flex flex-col gap-2">
						<label for="service-name" class="text-sm font-medium leading-none">
							Service Name
						</label>
						<Input
							id="service-name"
							placeholder="Enter service name"
							bind:value={serviceName}
						/>
					</div>
				{/if}

				<!-- Host -->
				<div class="flex flex-col gap-2">
					{#if isTraefikMeDomain}
						<AlertBlock type="info">
							<strong>Note:</strong> sslip.io is a public HTTP
							service and does not support SSL/HTTPS. HTTPS and
							certificate options will not have any effect.
						</AlertBlock>
					{/if}

					<label for="domain-host" class="text-sm font-medium leading-none">
						Host
					</label>
					<div class="flex gap-2">
						<Input
							id="domain-host"
							placeholder="api.dokploy.com"
							bind:value={host}
							aria-invalid={!!hostError || undefined}
						/>
						<TooltipProvider delayDuration={0}>
							<Tooltip>
								<TooltipTrigger>
									<Button
										variant="secondary"
										type="button"
										onclick={() => {
											// Generate sslip.io domain placeholder
											const suffix = Math.random().toString(16).slice(2, 10);
											host = `${suffix}.sslip.io`;
										}}
									>
										<Dices class="size-4 text-muted-foreground" />
									</Button>
								</TooltipTrigger>
								<TooltipContent side="left" sideOffset={5} class="max-w-[10rem]">
									<p>Generate sslip.io domain</p>
								</TooltipContent>
							</Tooltip>
						</TooltipProvider>
					</div>
					{#if hostError}
						<p class="text-sm font-medium text-destructive">{hostError}</p>
					{/if}
				</div>

				<!-- Path -->
				<div class="flex flex-col gap-2">
					<label for="domain-path" class="text-sm font-medium leading-none">
						Path
					</label>
					<Input
						id="domain-path"
						placeholder="/"
						bind:value={path}
					/>
				</div>

				<!-- Internal Path -->
				<div class="flex flex-col gap-2">
					<label for="domain-internal-path" class="text-sm font-medium leading-none">
						Internal Path
					</label>
					<p class="text-sm text-muted-foreground">
						The path where your application expects to receive
						requests internally (defaults to "/")
					</p>
					<Input
						id="domain-internal-path"
						placeholder="/"
						bind:value={internalPath}
					/>
				</div>

				<!-- Strip Path toggle -->
				<div class="flex flex-row items-center justify-between p-3 border rounded-lg shadow-sm">
					<div class="space-y-0.5">
						<label for="domain-strip-path" class="text-sm font-medium leading-none">
							Strip Path
						</label>
						<p class="text-sm text-muted-foreground">
							Remove the external path from the request before
							forwarding to the application
						</p>
					</div>
					<Switch
						id="domain-strip-path"
						checked={stripPath}
						onCheckedChange={(checked: boolean) => { stripPath = checked; }}
					/>
				</div>

				<!-- Container Port -->
				<div class="flex flex-col gap-2">
					<label for="domain-port" class="text-sm font-medium leading-none">
						Container Port
					</label>
					<p class="text-sm text-muted-foreground">
						The port where your application is running inside the
						container (e.g., 3000 for Node.js, 80 for Nginx, 8080
						for Java)
					</p>
					<Input
						id="domain-port"
						type="number"
						placeholder="3000"
						bind:value={port}
						aria-invalid={!!portError || undefined}
					/>
					{#if portError}
						<p class="text-sm font-medium text-destructive">{portError}</p>
					{/if}
				</div>

				<!-- Custom Entrypoint toggle -->
				<div class="flex flex-row items-center justify-between p-3 mt-4 border rounded-lg shadow-sm">
					<div class="space-y-0.5">
						<label for="domain-custom-entrypoint-toggle" class="text-sm font-medium leading-none">
							Custom Entrypoint
						</label>
						<p class="text-sm text-muted-foreground">
							Use custom entrypoint for domain
							<br />
							"web" and/or "websecure" is used by default.
						</p>
					</div>
					<Switch
						id="domain-custom-entrypoint-toggle"
						checked={useCustomEntrypoint}
						onCheckedChange={(checked: boolean) => {
							useCustomEntrypoint = checked;
							if (!checked) {
								customEntrypoint = "";
							}
						}}
					/>
				</div>

				{#if useCustomEntrypoint}
					<div class="flex flex-col gap-2">
						<label for="domain-custom-entrypoint" class="text-sm font-medium leading-none">
							Entrypoint Name
						</label>
						<Input
							id="domain-custom-entrypoint"
							placeholder="Enter entrypoint name manually"
							bind:value={customEntrypoint}
						/>
					</div>
				{/if}

				<!-- HTTPS toggle -->
				<div class="flex flex-row items-center justify-between p-3 mt-4 border rounded-lg shadow-sm">
					<div class="space-y-0.5">
						<label for="domain-https" class="text-sm font-medium leading-none">
							HTTPS
						</label>
						<p class="text-sm text-muted-foreground">
							Automatically provision SSL Certificate.
						</p>
					</div>
					<Switch
						id="domain-https"
						checked={https}
						onCheckedChange={(checked: boolean) => {
							https = checked;
							if (!checked) {
								certificateType = "";
								customCertResolver = "";
							}
						}}
					/>
				</div>

				{#if https}
					<!-- Certificate Provider select -->
					<div class="flex flex-col gap-2">
						<label for="domain-cert-type" class="text-sm font-medium leading-none">
							Certificate Provider
						</label>
						<select
							id="domain-cert-type"
							class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
							bind:value={certificateType}
							onchange={() => {
								if (certificateType !== "custom") {
									customCertResolver = "";
								}
								certificateTypeError = "";
							}}
						>
							<option value="">Select a certificate provider</option>
							<option value="none">None</option>
							<option value="letsencrypt">Let's Encrypt</option>
							<option value="custom">Custom</option>
						</select>
						{#if certificateTypeError}
							<p class="text-sm font-medium text-destructive">{certificateTypeError}</p>
						{/if}
					</div>

					{#if certificateType === "custom"}
						<div class="flex flex-col gap-2">
							<label for="domain-custom-cert" class="text-sm font-medium leading-none">
								Custom Certificate Resolver
							</label>
							<Input
								id="domain-custom-cert"
								placeholder="Enter your custom certificate resolver"
								bind:value={customCertResolver}
							/>
							{#if customCertResolverError}
								<p class="text-sm font-medium text-destructive">{customCertResolverError}</p>
							{/if}
						</div>
					{/if}
				{/if}

				<!-- Middlewares -->
				<div class="flex flex-col gap-2">
					<div class="flex items-center gap-2">
						<label class="text-sm font-medium leading-none">
							Middlewares
						</label>
						<TooltipProvider>
							<Tooltip>
								<TooltipTrigger>
									<div class="size-4 rounded-full bg-muted flex items-center justify-center text-[10px] font-bold">
										?
									</div>
								</TooltipTrigger>
								<TooltipContent class="max-w-[300px]">
									<p>
										Add Traefik middleware references. Middlewares
										must be defined in your Traefik configuration.
									</p>
								</TooltipContent>
							</Tooltip>
						</TooltipProvider>
					</div>
					<div class="flex flex-wrap gap-2 mb-2">
						{#each middlewares as name, index (index)}
							<Badge variant="secondary">
								{name}
								<X
									class="ml-1 size-3 cursor-pointer"
									onclick={() => removeMiddleware(index)}
								/>
							</Badge>
						{/each}
					</div>
					<div class="flex gap-2">
						<Input
							placeholder="e.g., rate-limit@file, auth@file"
							onkeydown={handleMiddlewareKeydown}
						/>
						<Button
							type="button"
							variant="secondary"
							onclick={handleAddMiddlewareClick}
						>
							Add
						</Button>
					</div>
				</div>
			</div>
		</form>

		<DialogFooter>
			<Button
				form="domain-form"
				type="submit"
				disabled={isPending}
				onclick={handleSubmit}
			>
				{#if isPending}
					<span class="size-4 animate-spin rounded-full border-2 border-current border-t-transparent" />
				{/if}
				{submitLabel}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
