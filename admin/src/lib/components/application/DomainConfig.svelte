<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/domains/show-domains.tsx

  Main domain management panel with grid/table view toggle, domain cards,
  add/edit/delete actions, DNS validation, and DNS helper modal.
  Visual parity: matches Dokploy's ShowDomains component exactly — same Card
  structure with "Domains" title + "Add Domain" button in CardHeader,
  same grid/table toggle with LayoutList/LayoutGrid icons, same empty state
  with GlobeIcon, same grid card layout per domain with badges and actions,
  same table view with filter input and column visibility dropdown,
  same Tailwind classes throughout.

  Usage:
    <DomainConfig
      id={applicationId}
      type="application"
    />
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Globe from "@lucide/svelte/icons/globe";
	import ExternalLink from "@lucide/svelte/icons/external-link";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import LayoutGrid from "@lucide/svelte/icons/layout-grid";
	import LayoutList from "@lucide/svelte/icons/layout-list";
	import ChevronDown from "@lucide/svelte/icons/chevron-down";
	import PenBox from "@lucide/svelte/icons/pen-box";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import Server from "@lucide/svelte/icons/server";
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import { Input } from "$lib/components/ui/input";
	import {
		DropdownMenu,
		DropdownMenuCheckboxItem,
		DropdownMenuContent,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { domainsApi, type Domain } from "$lib/api/client";
	import DnsHelperModal from "./DnsHelperModal.svelte";
	import DomainForm from "./DomainForm.svelte";
	import DeleteDialog from "$lib/components/shared/DeleteDialog.svelte";
	import type { DnsValidationState } from "./DnsRecord.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export type DomainConfigType = "application" | "compose";

	export interface DomainConfigProps {
		/** Application or compose ID */
		id: string;
		/** Whether this is for an application or compose service */
		type: DomainConfigType;
	}

	let { id, type }: DomainConfigProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let viewMode = $state<"grid" | "table">(
		typeof window !== "undefined"
			? (localStorage.getItem("domains-view-mode") as "grid" | "table") ?? "grid"
			: "grid",
	);
	let filterHost = $state("");
	let validationStates = $state<Record<string, DnsValidationState>>({});

	// Column visibility for table view
	let columnVisibility = $state<Record<string, boolean>>({
		serviceName: true,
		host: true,
		path: true,
		port: true,
		entrypoint: true,
		protocol: true,
		certificate: true,
		created: true,
		actions: true,
	});

	// ── Queries ──────────────────────────────────────────────────────────

	const domainsQuery = useQuery<Domain[]>(
		() =>
			type === "application"
				? domainsApi.listByApp(id)
				: domainsApi.listByCompose(id),
		30000,
	);

	const deleteMutation = useMutation<string, void>(
		async (domainId: string) => {
			await domainsApi.delete(domainId);
		},
		{
			onSuccess: () => {
				toast.success("Domain deleted successfully");
				domainsQuery.refetch();
			},
			onError: () => {
				toast.error("Error deleting domain");
			},
		},
	);

	// ── Derived ──────────────────────────────────────────────────────────

	let domains = $derived(domainsQuery.data ?? []);
	let isLoading = $derived(domainsQuery.isLoading);

	let filteredDomains = $derived(
		filterHost
			? domains.filter((d: Domain) =>
					d.host.toLowerCase().includes(filterHost.toLowerCase()),
				)
			: domains,
	);

	let visibleColumnCount = $derived(
		Object.values(columnVisibility).filter(Boolean).length,
	);

	// ── Handlers ─────────────────────────────────────────────────────────

	function toggleViewMode() {
		const next = viewMode === "grid" ? "table" : "grid";
		localStorage.setItem("domains-view-mode", next);
		viewMode = next;
	}

	async function handleValidateDomain(host: string) {
		validationStates = {
			...validationStates,
			[host]: { isLoading: true },
		};

		try {
			const result = await domainsApi.validate(host);
			validationStates = {
				...validationStates,
				[host]: {
					isLoading: false,
					isValid: result.isValid,
					error: result.error,
					resolvedIp: result.resolvedIp,
					cdnProvider: result.cdnProvider,
					message: result.error && result.isValid ? result.error : undefined,
				},
			};
		} catch (err) {
			const error = err instanceof Error ? err : new Error(String(err));
			validationStates = {
				...validationStates,
				[host]: {
					isLoading: false,
					isValid: false,
					error: error.message || "Failed to validate domain",
				},
			};
		}
	}

	async function handleDeleteDomain(domainId: string) {
		await deleteMutation.mutate(domainId);
	}

	function getDomainUrl(domain: Domain): string {
		return `${domain.https ? "https" : "http"}://${domain.host}${domain.path || "/"}`;
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowDomains exactly.
  Outer: "flex w-full flex-col gap-5"
  Card with bg-background, CardHeader flex-row items-center justify-between,
  CardTitle "text-xl" "Domains", CardDescription "Domains are used to access to the application"
  Grid mode: "grid grid-cols-1 gap-4 xl:grid-cols-2 w-full min-h-[40vh]"
  Table mode: filter input + column visibility dropdown + rounded-md border Table
  Empty state: GlobeIcon + "To access the application it is required to set at least 1 domain"
-->
<div class="flex w-full flex-col gap-5">
	<Card class="bg-background">
		<CardHeader class="flex flex-row items-center flex-wrap gap-4 justify-between">
			<div class="flex flex-col gap-1">
				<CardTitle class="text-xl">Domains</CardTitle>
				<CardDescription>
					Domains are used to access to the application
				</CardDescription>
			</div>

			<div class="flex flex-row gap-2 flex-wrap">
				{#if domains.length > 0}
					<Button
						variant="outline"
						size="icon"
						onclick={toggleViewMode}
					>
						{#if viewMode === "grid"}
							<LayoutList class="size-4" />
						{:else}
							<LayoutGrid class="size-4" />
						{/if}
					</Button>
					<DomainForm {id} {type}>
						<Button>
							<Globe class="size-4" /> Add Domain
						</Button>
					</DomainForm>
				{/if}
			</div>
		</CardHeader>
		<CardContent class="flex w-full flex-row gap-4">
			{#if isLoading}
				<div class="flex w-full flex-row gap-4 min-h-[40vh] justify-center items-center">
					<Loader2 class="size-5 animate-spin text-muted-foreground" />
					<span class="text-base text-muted-foreground">
						Loading domains...
					</span>
				</div>
			{:else if domains.length === 0}
				<div class="flex w-full flex-col items-center justify-center gap-3 min-h-[40vh]">
					<Globe class="size-8 text-muted-foreground" />
					<span class="text-base text-muted-foreground">
						To access the application it is required to set at least 1
						domain
					</span>
					<div class="flex flex-row gap-4 flex-wrap">
						<DomainForm {id} {type}>
							<Button>
								<Globe class="size-4" /> Add Domain
							</Button>
						</DomainForm>
					</div>
				</div>
			{:else if viewMode === "table"}
				<!-- Table view -->
				<div class="flex flex-col gap-4 w-full">
					<div class="flex items-center gap-2 max-sm:flex-wrap">
						<Input
							placeholder="Filter by host..."
							bind:value={filterHost}
							class="md:max-w-sm"
						/>
						<DropdownMenu>
							<DropdownMenuTrigger>
								<Button
									variant="outline"
									class="sm:ml-auto max-sm:w-full"
								>
									Columns <ChevronDown class="ml-2 h-4 w-4" />
								</Button>
							</DropdownMenuTrigger>
							<DropdownMenuContent align="end">
								{#each Object.keys(columnVisibility) as colKey}
									<DropdownMenuCheckboxItem
										checked={columnVisibility[colKey]}
										onCheckedChange={(checked: boolean) => {
											columnVisibility = {
												...columnVisibility,
												[colKey]: checked,
											};
										}}
										class="capitalize"
									>
										{colKey}
									</DropdownMenuCheckboxItem>
								{/each}
							</DropdownMenuContent>
						</DropdownMenu>
					</div>

					<div class="rounded-md border">
						<Table>
							<TableHeader>
								<TableRow>
									{#if columnVisibility.serviceName && type === "compose"}
										<TableHead>Service</TableHead>
									{/if}
									{#if columnVisibility.host}
										<TableHead>Host</TableHead>
									{/if}
									{#if columnVisibility.path}
										<TableHead>Path</TableHead>
									{/if}
									{#if columnVisibility.port}
										<TableHead>Port</TableHead>
									{/if}
									{#if columnVisibility.protocol}
										<TableHead>Protocol</TableHead>
									{/if}
									{#if columnVisibility.certificate}
										<TableHead>Certificate</TableHead>
									{/if}
									{#if columnVisibility.created}
										<TableHead>Created</TableHead>
									{/if}
									{#if columnVisibility.actions}
										<TableHead>Actions</TableHead>
									{/if}
								</TableRow>
							</TableHeader>
							<TableBody>
								{#if filteredDomains.length > 0}
									{#each filteredDomains as domain (domain.id)}
										<TableRow>
											{#if columnVisibility.serviceName && type === "compose"}
												<TableCell>
													<Badge variant="outline">
														<Server class="size-3 mr-1" />
														Service
													</Badge>
												</TableCell>
											{/if}
											{#if columnVisibility.host}
												<TableCell>
													<a
														class="flex items-center gap-2 font-medium hover:underline"
														target="_blank"
														href={getDomainUrl(domain)}
													>
														{domain.host}
														<ExternalLink class="size-3" />
													</a>
												</TableCell>
											{/if}
											{#if columnVisibility.path}
												<TableCell>
													<div class="font-mono text-sm">
														{domain.path || "/"}
													</div>
												</TableCell>
											{/if}
											{#if columnVisibility.port}
												<TableCell>
													<Badge variant="secondary">{domain.port}</Badge>
												</TableCell>
											{/if}
											{#if columnVisibility.protocol}
												<TableCell>
													<Badge variant={domain.https ? "outline" : "secondary"}>
														{domain.https ? "HTTPS" : "HTTP"}
													</Badge>
												</TableCell>
											{/if}
											{#if columnVisibility.certificate}
												<TableCell>
													{#if domain.certificate_type}
														<Badge variant="outline" class="capitalize">
															{domain.certificate_type}
														</Badge>
													{/if}
												</TableCell>
											{/if}
											{#if columnVisibility.created}
												<TableCell>
													<div class="text-sm text-muted-foreground">
														{new Date(domain.created_at).toLocaleDateString()}
													</div>
												</TableCell>
											{/if}
											{#if columnVisibility.actions}
												<TableCell>
													<div class="flex items-center gap-2">
														{#if !domain.host.includes("sslip.io")}
															<DnsHelperModal
																host={domain.host}
																https={domain.https}
																path={domain.path || undefined}
															>
																<Button variant="ghost" size="icon">
																	<Globe class="size-4" />
																</Button>
															</DnsHelperModal>
														{/if}
														<DomainForm {id} {type} domainId={domain.id}>
															<Button
																variant="ghost"
																size="icon"
																class="group hover:bg-blue-500/10 h-8 w-8"
															>
																<PenBox class="size-3.5 text-primary group-hover:text-blue-500" />
															</Button>
														</DomainForm>
														<DeleteDialog
															title="Delete Domain"
															description="Are you sure you want to delete this domain?"
															ondelete={() => handleDeleteDomain(domain.id)}
														>
															<Button
																variant="ghost"
																size="icon"
																class="group hover:bg-red-500/10 h-8 w-8"
															>
																<Trash2 class="size-4 text-primary group-hover:text-red-500" />
															</Button>
														</DeleteDialog>
													</div>
												</TableCell>
											{/if}
										</TableRow>
									{/each}
								{:else}
									<TableRow>
										<TableCell colspan={visibleColumnCount} class="h-24 text-center">
											No results.
										</TableCell>
									</TableRow>
								{/if}
							</TableBody>
						</Table>
					</div>
				</div>
			{:else}
				<!-- Grid view -->
				<div class="grid grid-cols-1 gap-4 xl:grid-cols-2 w-full min-h-[40vh]">
					{#each domains as item (item.id)}
						{@const validationState = validationStates[item.host]}
						<Card class="relative overflow-hidden w-full border transition-all hover:shadow-md bg-transparent h-fit">
							<CardContent class="p-6">
								<div class="flex flex-col gap-4">
									<!-- Service & Domain Info -->
									<div class="flex items-center justify-between flex-wrap gap-y-2">
										<Badge variant="outline" class="w-fit">
											<Server class="size-3 mr-1" />
											{type === "compose" ? "Service" : "App"}
										</Badge>
										<div class="flex gap-2 flex-wrap">
											{#if !item.host.includes("sslip.io")}
												<DnsHelperModal
													host={item.host}
													https={item.https}
													path={item.path || undefined}
												>
													<Button variant="ghost" size="icon" class="group">
														<Globe class="size-4" />
													</Button>
												</DnsHelperModal>
											{/if}
											<DomainForm {id} {type} domainId={item.id}>
												<Button
													variant="ghost"
													size="icon"
													class="group hover:bg-blue-500/10"
												>
													<PenBox class="size-3.5 text-primary group-hover:text-blue-500" />
												</Button>
											</DomainForm>
											<DeleteDialog
												title="Delete Domain"
												description="Are you sure you want to delete this domain?"
												ondelete={() => handleDeleteDomain(item.id)}
											>
												<Button
													variant="ghost"
													size="icon"
													class="group hover:bg-red-500/10"
													disabled={deleteMutation.isPending}
												>
													<Trash2 class="size-4 text-primary group-hover:text-red-500" />
												</Button>
											</DeleteDialog>
										</div>
									</div>

									<!-- Domain link -->
									<div class="w-full break-all">
										<a
											class="flex items-center gap-2 text-base font-medium hover:underline"
											target="_blank"
											href={getDomainUrl(item)}
										>
											{item.host}
											<ExternalLink class="size-4 min-w-4" />
										</a>
									</div>

									<!-- Domain detail badges -->
									<div class="flex flex-wrap gap-3">
										<Badge variant="secondary">
											Path: {item.path || "/"}
										</Badge>
										<Badge variant="secondary">
											Port: {item.port}
										</Badge>
										<Badge variant={item.https ? "outline" : "secondary"}>
											{item.https ? "HTTPS" : "HTTP"}
										</Badge>
										{#if item.certificate_type}
											<Badge variant="outline">
												Cert: {item.certificate_type}
											</Badge>
										{/if}

										<!-- DNS validation badge -->
										{#if !item.host.includes("sslip.io")}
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
												onclick={() => handleValidateDomain(item.host)}
											>
												{#if validationState?.isLoading}
													<Loader2 class="size-3 mr-1 animate-spin" />
													Checking DNS...
												{:else if validationState?.isValid}
													<Badge variant="outline" class="bg-green-500/10 text-green-500">
														DNS Valid
													</Badge>
												{:else if validationState?.error}
													{validationState.error}
												{:else}
													Validate DNS
												{/if}
											</button>
										{/if}
									</div>
								</div>
							</CardContent>
						</Card>
					{/each}
				</div>
			{/if}
		</CardContent>
	</Card>
</div>
