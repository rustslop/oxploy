<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/domains/columns.tsx
  //! and: dokploy/apps/dokploy/components/dashboard/application/domains/show-domains.tsx (grid card detail rows)

  DNS record display badge for a single domain entry.
  Visual parity: matches Dokploy's grid-card badge rows exactly — same
  TooltipProvider > Tooltip > Badge structure, same badge variants
  (secondary for path/port, outline for HTTPS/cert, color-coded for validation),
  same icon usage (InfoIcon, CheckCircle2, XCircle, Loader2, RefreshCw),
  same Tailwind classes for valid/invalid/pending states.

  Usage:
    <DnsRecord
      domain={domainObj}
      validationState={validationStates[domain.host]}
      onvalidate={() => handleValidate(domain.host)}
    />
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import Info from "@lucide/svelte/icons/info";
	import CheckCircle2 from "@lucide/svelte/icons/circle-check";
	import XCircle from "@lucide/svelte/icons/x-circle";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import RefreshCw from "@lucide/svelte/icons/refresh-cw";

	// ── Types ────────────────────────────────────────────────────────────

	/**
	 * Validation state for a domain's DNS configuration.
	 * Matches Dokploy's ValidationState from show-domains.tsx.
	 */
	export interface DnsValidationState {
		isLoading: boolean;
		isValid?: boolean;
		error?: string;
		resolvedIp?: string;
		message?: string;
		cdnProvider?: string;
	}

	/**
	 * Domain data interface matching the API Domain type plus display fields.
	 */
	export interface DnsRecordDomain {
		/** Unique domain identifier */
		id: string;
		/** Domain hostname */
		host: string;
		/** URL path */
		path: string | null;
		/** Container port */
		port: number;
		/** Whether HTTPS is enabled */
		https: boolean;
		/** SSL certificate type */
		certificateType: string | null;
		/** Traefik middleware references */
		middlewares: string[];
		/** Service name (compose only) */
		serviceName?: string | null;
		/** Custom entrypoint */
		customEntrypoint?: string | null;
	}

	export interface DnsRecordProps {
		/** Domain data to display */
		domain: DnsRecordDomain;
		/** Current DNS validation state (optional) */
		validationState?: DnsValidationState;
		/** Callback when user clicks the validate badge */
		onvalidate?: () => void;
		/** Additional CSS class */
		class?: string;
	}

	let {
		domain,
		validationState,
		onvalidate,
		class: className,
	}: DnsRecordProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	let isSslipDomain = $derived(domain.host.includes("sslip.io"));
</script>

<!--
  Visual parity: matches Dokploy's grid-card "flex flex-wrap gap-3" badge row
  from show-domains.tsx exactly — same Badge variants, same tooltip structure,
  same validation badge color classes.
-->
<div class={cn("flex flex-wrap gap-3", className)}>
	<!-- Path badge -->
	<TooltipProvider>
		<Tooltip>
			<TooltipTrigger>
				<Badge variant="secondary">
					<Info class="size-3 mr-1" />
					Path: {domain.path || "/"}
				</Badge>
			</TooltipTrigger>
			<TooltipContent>
				URL path for this service
			</TooltipContent>
		</Tooltip>
	</TooltipProvider>

	<!-- Port badge -->
	<TooltipProvider>
		<Tooltip>
			<TooltipTrigger>
				<Badge variant="secondary">
					<Info class="size-3 mr-1" />
					Port: {domain.port}
				</Badge>
			</TooltipTrigger>
			<TooltipContent>
				Container port exposed
			</TooltipContent>
		</Tooltip>
	</TooltipProvider>

	<!-- HTTPS badge -->
	<TooltipProvider>
		<Tooltip>
			<TooltipTrigger>
				<Badge variant={domain.https ? "outline" : "secondary"}>
					{domain.https ? "HTTPS" : "HTTP"}
				</Badge>
			</TooltipTrigger>
			<TooltipContent>
				{domain.https
					? "Secure HTTPS connection"
					: "Standard HTTP connection"}
			</TooltipContent>
		</Tooltip>
	</TooltipProvider>

	<!-- Certificate type badge -->
	{#if domain.certificateType}
		<TooltipProvider>
			<Tooltip>
				<TooltipTrigger>
					<Badge variant="outline">
						Cert: {domain.certificateType}
					</Badge>
				</TooltipTrigger>
				<TooltipContent>
					SSL Certificate Provider
				</TooltipContent>
			</Tooltip>
		</TooltipProvider>
	{/if}

	<!-- Middleware badges -->
	{#each domain.middlewares as middleware, i (i)}
		<TooltipProvider>
			<Tooltip>
				<TooltipTrigger>
					<Badge variant="secondary">
						<Info class="size-3 mr-1" />
						Middleware: {middleware}
					</Badge>
				</TooltipTrigger>
				<TooltipContent>
					Traefik middleware reference
				</TooltipContent>
			</Tooltip>
		</TooltipProvider>
	{/each}

	<!-- DNS Validation badge (skip for sslip.io domains) -->
	{#if !isSslipDomain}
		<TooltipProvider>
			<Tooltip>
				<TooltipTrigger>
					<button
						type="button"
						class={cn(
							"inline-flex items-center rounded-md border px-2.5 py-0.5 text-xs font-semibold transition-colors focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2 cursor-pointer",
							validationState?.isValid
								? "bg-green-500/10 text-green-500 border-green-500/20"
								: validationState?.error
									? "bg-red-500/10 text-red-500 border-red-500/20"
									: "bg-yellow-500/10 text-yellow-500 border-yellow-500/20",
						)}
						onclick={onvalidate}
					>
						{#if validationState?.isLoading}
							<Loader2 class="size-3 mr-1 animate-spin" />
							Checking DNS...
						{:else if validationState?.isValid}
							<CheckCircle2 class="size-3 mr-1" />
							{validationState.message && validationState.cdnProvider
								? `Behind ${validationState.cdnProvider}`
								: "DNS Valid"}
						{:else if validationState?.error}
							<XCircle class="size-3 mr-1" />
							{validationState.error}
						{:else}
							<RefreshCw class="size-3 mr-1" />
							Validate DNS
						{/if}
					</button>
				</TooltipTrigger>
				<TooltipContent class="max-w-xs">
					{#if validationState?.error}
						<div class="flex flex-col gap-1">
							<p class="font-medium text-red-500">Error:</p>
							<p>{validationState.error}</p>
						</div>
					{:else}
						Click to validate DNS configuration
					{/if}
				</TooltipContent>
			</Tooltip>
		</TooltipProvider>
	{/if}
</div>
