<script lang="ts">
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Plus, ShieldCheck } from "lucide-svelte";

	const certificates: Array<{ id: string; domain: string; type: string; expires: string; autoRenew: boolean }> = [];
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Certificates</h1>
				<Button>
					<Plus class="size-4" />
					Add Certificate
				</Button>
			</div>

			{#if certificates.length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<ShieldCheck class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No certificates</p>
						<p class="text-xs text-muted-foreground mt-1">
							Add TLS certificates for HTTPS. Let's Encrypt certificates are auto-generated when you enable HTTPS on an application.
						</p>
					</div>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Domain</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Type</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Expires</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Auto-Renew</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each certificates as cert (cert.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 font-medium">{cert.domain}</td>
									<td class="px-5 py-3 text-muted-foreground">{cert.type}</td>
									<td class="px-5 py-3 text-muted-foreground">{cert.expires}</td>
									<td class="px-5 py-3">
										{#if cert.autoRenew}
											<span class="text-xs text-emerald-600">Yes</span>
										{:else}
											<span class="text-xs text-muted-foreground">No</span>
										{/if}
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>
