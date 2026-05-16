<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		CreditCard,
		CheckCircle2,
		AlertTriangle,
		Loader2,
		MinusIcon,
		PlusIcon,
		Crown,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import { Separator } from "$lib/components/ui/separator";

	let isCloud = $derived(typeof window !== "undefined" && (window as any).__OXPLOY_CLOUD__ === true);
	let isAnnual = $state(false);
	let hobbyServerQty = $state(1);
	let startupServerQty = $state(3);
	let activeTab = $state("subscription");

	const STARTUP_SERVERS_INCLUDED = 3;

	function calculatePriceHobby(count: number, annual: boolean): number {
		const perServerMonthly = 4.5;
		const perServerAnnual = 43.2;
		return annual ? count * perServerAnnual : count * perServerMonthly;
	}

	function calculatePriceStartup(count: number, annual: boolean): number {
		const baseMonthly = 15;
		const extraMonthly = 4.5;
		const baseAnnual = 144;
		const extraAnnual = 43.2;
		if (count <= STARTUP_SERVERS_INCLUDED) return annual ? baseAnnual : baseMonthly;
		return annual
			? baseAnnual + (count - STARTUP_SERVERS_INCLUDED) * extraAnnual
			: baseMonthly + (count - STARTUP_SERVERS_INCLUDED) * extraMonthly;
	}

	interface BillingData {
		isCloud: boolean;
		currentPlan: string;
		serversUsed: number;
		serversMax: number;
		stripeCustomerId: string | null;
	}

	const billing = useQuery<BillingData>(async () => {
		return { isCloud: true, currentPlan: "free", serversUsed: 0, serversMax: 1, stripeCustomerId: null };
	});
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
							Billing and subscription management is available on Oxploy Cloud.
							Upgrade to unlock advanced features, priority support, and more.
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
		<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-6xl mx-auto">
			<div class="rounded-xl bg-background shadow-md">
				<CardHeader class="flex flex-row items-start justify-between">
					<div>
						<CardTitle class="text-xl flex flex-row gap-2">
							<CreditCard class="size-6 text-muted-foreground self-center" />
							Billing
						</CardTitle>
						<CardDescription>
							Manage your subscription and invoices
						</CardDescription>
					</div>
				</CardHeader>
				<CardContent class="space-y-4 py-4 border-t">
					<nav class="flex space-x-2 border-b">
						<button
							class="flex items-center gap-2 px-4 py-2 text-sm font-medium border-b-2 transition-colors {activeTab === 'subscription' ? 'border-primary text-primary' : 'border-transparent text-muted-foreground hover:text-primary hover:border-muted'}"
							onclick={() => activeTab = "subscription"}
						>
							<CreditCard class="size-4" />
							Subscription
						</button>
						<button
							class="flex items-center gap-2 px-4 py-2 text-sm font-medium border-b-2 transition-colors {activeTab === 'invoices' ? 'border-primary text-primary' : 'border-transparent text-muted-foreground hover:text-primary hover:border-muted'}"
							onclick={() => activeTab = "invoices"}
						>
							Invoice
						</button>
					</nav>

					<div class="flex flex-col gap-4 w-full mt-6">
						{#if activeTab === "subscription"}
							<!-- Current plan usage -->
							<div class="space-y-2 flex flex-col">
								<h3 class="text-lg font-medium">Servers Plan</h3>
								<p class="text-sm text-muted-foreground">
									You have {billing.data?.serversUsed ?? 0} server on your plan of {billing.data?.serversMax ?? 1} servers
								</p>
								<div class="w-full max-w-lg">
									<div class="h-2 w-full rounded-full bg-muted overflow-hidden">
										<div
											class="h-full rounded-full bg-primary transition-all"
											style="width: {Math.min(((billing.data?.serversUsed ?? 0) / Math.max(billing.data?.serversMax ?? 1, 1)) * 100, 100)}%"
										></div>
									</div>
								</div>
								{#if (billing.data?.serversMax ?? 1) <= (billing.data?.serversUsed ?? 0)}
									<div class="flex flex-row gap-4 p-2 bg-yellow-50 dark:bg-yellow-950 rounded-lg items-center">
										<AlertTriangle class="size-4 text-yellow-600 dark:text-yellow-400" />
										<span class="text-sm text-yellow-600 dark:text-yellow-400">
											You have reached the maximum number of servers. Please upgrade your plan.
										</span>
									</div>
								{/if}
							</div>

							<!-- Pricing toggle -->
							<div class="flex gap-2 flex-wrap">
								<Button
									variant={!isAnnual ? "default" : "outline"}
									size="sm"
									class="min-w-[6rem]"
									onclick={() => isAnnual = false}
								>
									Monthly
								</Button>
								<Button
									variant={isAnnual ? "default" : "outline"}
									size="sm"
									class="min-w-[6rem]"
									onclick={() => isAnnual = true}
								>
									Annual (20% off)
								</Button>
							</div>

							<!-- Pricing cards -->
							<div class="grid gap-6 sm:grid-cols-2 lg:grid-cols-3">
								<!-- Free -->
								<section class="flex flex-col rounded-2xl border border-border px-5 py-6 shadow-sm">
									<h3 class="text-xl font-bold tracking-tight text-foreground">Free</h3>
									<p class="mt-1 text-sm text-muted-foreground">
										Everything you need to get started
									</p>
									<div class="mt-4">
										<p class="text-2xl font-semibold text-foreground">$0/mo</p>
									</div>
									<ul class="mt-5 flex flex-col gap-2 text-sm text-muted-foreground">
										{#each ["1 Server", "Unlimited Deployments", "Unlimited Applications", "Unlimited Databases", "1 User", "Community Support"] as feature}
											<li class="flex items-start gap-2">
												<CheckCircle2 class="size-4 shrink-0 text-green-600 dark:text-green-500 mt-0.5" />
												<span>{feature}</span>
											</li>
										{/each}
									</ul>
									<div class="mt-6">
										<Button variant="outline" class="w-full" disabled>Current Plan</Button>
									</div>
								</section>

								<!-- Hobby -->
								<section class="flex flex-col rounded-2xl border-2 border-primary px-5 py-6 shadow-sm">
									<div class="mb-3 flex flex-wrap gap-2">
										<Badge variant="default">Recommended</Badge>
										{#if isAnnual}
											<Badge variant="secondary">20% off</Badge>
										{/if}
									</div>
									<h3 class="text-xl font-bold tracking-tight text-foreground">Hobby</h3>
									<p class="mt-1 text-sm text-muted-foreground">
										For individual developers
									</p>
									<div class="mt-4">
										<p class="text-2xl font-semibold text-foreground">
											${calculatePriceHobby(hobbyServerQty, isAnnual).toFixed(2)}/{isAnnual ? "yr" : "mo"}
										</p>
									</div>
									<ul class="mt-5 flex flex-col gap-2 text-sm text-muted-foreground">
										{#each ["Unlimited Deployments", "Unlimited Databases", "Unlimited Applications", "Add servers as needed", "2 Environments", "Volume Backups", "Email Support"] as feature}
											<li class="flex items-start gap-2">
												<CheckCircle2 class="size-4 shrink-0 text-green-600 dark:text-green-500 mt-0.5" />
												<span>{feature}</span>
											</li>
										{/each}
									</ul>
									<div class="mt-6 flex flex-col gap-3">
										<div class="flex items-center gap-2">
											<span class="text-sm text-muted-foreground">Servers:</span>
											<Button variant="outline" size="icon" class="size-8" disabled={hobbyServerQty <= 1} onclick={() => hobbyServerQty = Math.max(1, hobbyServerQty - 1)}>
												<MinusIcon class="size-4" />
											</Button>
											<span class="w-8 text-center text-sm font-medium">{hobbyServerQty}</span>
											<Button variant="outline" size="icon" class="size-8" onclick={() => hobbyServerQty += 1}>
												<PlusIcon class="size-4" />
											</Button>
										</div>
										<Button class="w-full">Get Started</Button>
									</div>
								</section>

								<!-- Enterprise -->
								<section class="flex flex-col rounded-2xl border border-border px-5 py-6 shadow-sm">
									<h3 class="text-xl font-bold tracking-tight text-foreground">Enterprise</h3>
									<p class="mt-1 text-sm text-muted-foreground">
										For large organizations
									</p>
									<div class="mt-4">
										<p class="text-2xl font-semibold text-foreground">Contact Sales</p>
									</div>
									<ul class="mt-5 flex flex-col gap-2 text-sm text-muted-foreground">
										{#each ["Unlimited Servers", "Unlimited Organizations", "Fine-grained RBAC", "SSO / SAML", "Audit Logs", "White Labeling", "Priority Support"] as feature}
											<li class="flex items-start gap-2">
												<CheckCircle2 class="size-4 shrink-0 text-green-600 dark:text-green-500 mt-0.5" />
												<span>{feature}</span>
											</li>
										{/each}
									</ul>
									<Button variant="outline" class="mt-6 w-full">Contact Sales</Button>
								</section>
							</div>
						{:else if activeTab === "invoices"}
							<div class="flex flex-col items-center justify-center min-h-[20vh] gap-2">
								<span class="text-base text-muted-foreground">No invoices yet</span>
								<p class="text-sm text-muted-foreground">Your invoices will appear here once you have a subscription.</p>
							</div>
						{/if}
					</div>
				</CardContent>
			</div>
		</Card>
	</div>
{/if}
