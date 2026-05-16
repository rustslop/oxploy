<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		FileText,
		Download,
		ExternalLink,
		Loader2,
		Crown,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { Badge } from "$lib/components/ui/badge";

	let isCloud = $derived(typeof window !== "undefined" && (window as any).__OXPLOY_CLOUD__ === true);

	interface Invoice {
		id: string;
		number: string;
		created: number;
		dueDate: number | null;
		amountDue: number;
		currency: string;
		status: "paid" | "open" | "draft" | "void" | "uncollectible" | null;
		hostedInvoiceUrl: string | null;
		invoicePdf: string | null;
	}

	const invoices = useQuery<Invoice[]>(async () => []);

	function formatDate(timestamp: number | null): string {
		if (!timestamp) return "-";
		return new Date(timestamp * 1000).toLocaleDateString("en-US", {
			year: "numeric",
			month: "short",
			day: "numeric",
		});
	}

	function formatAmount(amount: number, currency: string): string {
		return new Intl.NumberFormat("en-US", {
			style: "currency",
			currency: currency.toUpperCase(),
		}).format(amount / 100);
	}

	function statusVariant(status: string | null): "default" | "secondary" | "destructive" {
		if (status === "paid") return "default";
		if (status === "open" || status === "draft") return "secondary";
		return "destructive";
	}

	function statusLabel(status: string | null): string {
		if (!status) return "Unknown";
		return status.charAt(0).toUpperCase() + status.slice(1);
	}
</script>

{#if !isCloud}
	<div class="w-full">
		<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
			<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
				<div class="flex flex-col items-center justify-center gap-6 py-20 text-center">
					<div class="rounded-full bg-muted p-6">
						<Crown class="size-12 text-muted-foreground" />
					</div>
					<div>
						<h1 class="text-2xl font-semibold tracking-tight">Upgrade to Oxploy Cloud</h1>
						<p class="text-sm text-muted-foreground mt-2 max-w-md">
							Billing and invoice management is available on Oxploy Cloud.
						</p>
					</div>
					<Button size="lg">
						<Crown class="mr-2 size-4" />
						Upgrade to Cloud
					</Button>
				</div>
			</div>
		</Card>
	</div>
{:else}
	<div class="w-full">
		<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
			<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
				<div class="flex items-center justify-between">
					<h1 class="text-2xl font-semibold tracking-tight">Invoices</h1>
				</div>

				{#if invoices.isLoading}
					<div class="flex items-center justify-center min-h-[20vh]">
						<span class="text-base text-muted-foreground flex flex-row gap-3 items-center">
							Loading invoices...
							<Loader2 class="size-4 animate-spin" />
						</span>
					</div>
				{:else if invoices.data && invoices.data.length > 0}
					<div class="rounded-md border">
						<Table>
							<TableHeader>
								<TableRow>
									<TableHead>Invoice</TableHead>
									<TableHead>Date</TableHead>
									<TableHead>Due Date</TableHead>
									<TableHead>Amount</TableHead>
									<TableHead>Status</TableHead>
									<TableHead class="text-right">Actions</TableHead>
								</TableRow>
							</TableHeader>
							<TableBody>
								{#each invoices.data as invoice (invoice.id)}
									<TableRow>
										<TableCell class="font-medium">
											{invoice.number || invoice.id.slice(0, 12)}
										</TableCell>
										<TableCell>{formatDate(invoice.created)}</TableCell>
										<TableCell>{formatDate(invoice.dueDate)}</TableCell>
										<TableCell>{formatAmount(invoice.amountDue, invoice.currency)}</TableCell>
										<TableCell>
											<Badge variant={statusVariant(invoice.status)}>{statusLabel(invoice.status)}</Badge>
										</TableCell>
										<TableCell class="text-right">
											<div class="flex justify-end gap-2">
												{#if invoice.hostedInvoiceUrl}
													<Button
														variant="outline"
														size="sm"
														onclick={() => window.open(invoice.hostedInvoiceUrl!, "_blank")}
													>
														<ExternalLink class="size-4" />
													</Button>
												{/if}
												{#if invoice.invoicePdf}
													<Button
														variant="outline"
														size="sm"
														onclick={() => window.open(invoice.invoicePdf!, "_blank")}
													>
														<Download class="size-4" />
													</Button>
												{/if}
											</div>
										</TableCell>
									</TableRow>
								{/each}
							</TableBody>
						</Table>
					</div>
				{:else}
					<div class="flex flex-col items-center justify-center min-h-[20vh] gap-2">
						<FileText class="size-12 text-muted-foreground" />
						<p class="text-base text-muted-foreground">No invoices found</p>
						<p class="text-sm text-muted-foreground">
							Your invoices will appear here once you have a subscription.
						</p>
					</div>
				{/if}
			</div>
		</Card>
	</div>
{/if}
