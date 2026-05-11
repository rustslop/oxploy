<script lang="ts">
	import { createQuery } from "@tanstack/svelte-query";
	import { Container, Box, Network, HardDrive, AlertCircle } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { dockerApi } from "$lib/api/client";

	const tabs = [
		{ id: "containers", label: "Containers", icon: Container },
		{ id: "images", label: "Images", icon: Box },
		{ id: "networks", label: "Networks", icon: Network },
		{ id: "volumes", label: "Volumes", icon: HardDrive },
	] as const;

	type TabId = (typeof tabs)[number]["id"];

	let activeTab = $state<TabId>("containers");

	const containers = createQuery(() => ({
		queryKey: ["docker", "containers"],
		queryFn: () => dockerApi.containers(),
		refetchInterval: 10_000,
	}));

	const images = createQuery(() => ({
		queryKey: ["docker", "images"],
		queryFn: () => dockerApi.images(),
	}));

	const networks = createQuery(() => ({
		queryKey: ["docker", "networks"],
		queryFn: () => dockerApi.networks(),
	}));

	const volumes = createQuery(() => ({
		queryKey: ["docker", "volumes"],
		queryFn: () => dockerApi.volumes(),
	}));

	const statusDot: Record<string, string> = {
		running: "bg-emerald-500",
		exited: "bg-red-500",
		paused: "bg-amber-500",
		restarting: "bg-amber-500",
		created: "bg-muted-foreground/40",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<!-- Header -->
			<div class="flex items-center gap-3">
				<Container class="size-5 text-muted-foreground" />
				<h1 class="text-3xl font-semibold tracking-tight">Docker</h1>
			</div>

			<!-- Tabs -->
			<div class="flex gap-1 border-b">
				{#each tabs as tab (tab.id)}
					{@const Icon = tab.icon}
					<button
						class="flex items-center gap-2 px-4 py-2.5 text-sm font-medium border-b-2 transition-colors {activeTab === tab.id
							? "border-foreground text-foreground"
							: "border-transparent text-muted-foreground hover:text-foreground hover:border-muted-foreground/40"}"
						onclick={() => (activeTab = tab.id)}
					>
						<Icon class="size-4" />
						{tab.label}
					</button>
				{/each}
			</div>

			<!-- Tab content -->
			<div class="flex-1 overflow-auto">
				{#if activeTab === "containers"}
					{#if containers.isLoading}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Status</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">CPU %</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">Memory</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each Array(5) as _}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3"><Skeleton class="h-4 w-28 rounded" /></td>
												<td class="px-4 py-3"><Skeleton class="h-4 w-36 rounded" /></td>
												<td class="px-4 py-3"><Skeleton class="h-4 w-16 rounded-full" /></td>
												<td class="px-4 py-3 text-right"><Skeleton class="h-4 w-12 rounded ml-auto" /></td>
												<td class="px-4 py-3 text-right"><Skeleton class="h-4 w-16 rounded ml-auto" /></td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{:else if containers.isError}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center">
							<AlertCircle class="size-8 text-red-500 opacity-60" />
							<span class="text-sm text-muted-foreground">Failed to load containers.</span>
							<Button variant="outline" size="sm" onclick={() => containers.refetch()}>Retry</Button>
						</div>
					{:else if containers.data?.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Container class="size-8 opacity-40" />
							<span>No containers found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Image</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Status</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">CPU %</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">Memory</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden xl:table-cell">Ports</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each containers.data as c (c.containerId)}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3 font-medium">{c.name}</td>
												<td class="px-4 py-3 text-muted-foreground font-mono text-xs">{c.image}</td>
												<td class="px-4 py-3">
													<span class="inline-flex items-center gap-1.5">
														<span class="size-2 rounded-full {statusDot[c.status] ?? statusDot.created}" aria-hidden="true"></span>
														{c.status}
													</span>
												</td>
												<td class="px-4 py-3 text-right tabular-nums">{c.cpuPercent.toFixed(2)}%</td>
												<td class="px-4 py-3 text-right tabular-nums">{c.memoryUsageMb.toFixed(1)} MiB</td>
												<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden xl:table-cell">{c.ports}</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{/if}

				{:else if activeTab === "images"}
					{#if images.isLoading}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Repository</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Tag</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each Array(5) as _}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3"><Skeleton class="h-4 w-32 rounded" /></td>
												<td class="px-4 py-3"><Skeleton class="h-4 w-20 rounded" /></td>
												<td class="px-4 py-3 text-right"><Skeleton class="h-4 w-16 rounded ml-auto" /></td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{:else if images.isError}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center">
							<AlertCircle class="size-8 text-red-500 opacity-60" />
							<span class="text-sm text-muted-foreground">Failed to load images.</span>
							<Button variant="outline" size="sm" onclick={() => images.refetch()}>Retry</Button>
						</div>
					{:else if images.data?.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Box class="size-8 opacity-40" />
							<span>No images found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Repository</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Tag</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden md:table-cell">Image ID</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each images.data as img (img.imageId)}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3 font-medium">{img.repository}</td>
												<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{img.tag}</span></td>
												<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden md:table-cell">{img.imageId.slice(0, 16)}...</td>
												<td class="px-4 py-3 text-right tabular-nums">{img.size}</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{/if}

				{:else if activeTab === "networks"}
					{#if networks.isLoading}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden sm:table-cell">Scope</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Attachable</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each Array(4) as _}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3"><Skeleton class="h-4 w-32 rounded" /></td>
												<td class="px-4 py-3"><Skeleton class="h-4 w-16 rounded" /></td>
												<td class="px-4 py-3 hidden sm:table-cell"><Skeleton class="h-4 w-12 rounded" /></td>
												<td class="px-4 py-3"><Skeleton class="h-4 w-10 rounded" /></td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{:else if networks.isError}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center">
							<AlertCircle class="size-8 text-red-500 opacity-60" />
							<span class="text-sm text-muted-foreground">Failed to load networks.</span>
							<Button variant="outline" size="sm" onclick={() => networks.refetch()}>Retry</Button>
						</div>
					{:else if networks.data?.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<Network class="size-8 opacity-40" />
							<span>No networks found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden sm:table-cell">Scope</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Attachable</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each networks.data as net (net.networkId)}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3 font-medium">{net.name}</td>
												<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{net.driver}</span></td>
												<td class="px-4 py-3 text-muted-foreground hidden sm:table-cell">{net.scope}</td>
												<td class="px-4 py-3">
													{#if net.attachable}
														<span class="inline-flex items-center gap-1 text-emerald-600 text-xs font-medium">Yes</span>
													{:else}
														<span class="text-muted-foreground text-xs">No</span>
													{/if}
												</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{/if}

				{:else if activeTab === "volumes"}
					{#if volumes.isLoading}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden md:table-cell">Mountpoint</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each Array(4) as _}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3"><Skeleton class="h-4 w-32 rounded" /></td>
												<td class="px-4 py-3"><Skeleton class="h-4 w-16 rounded" /></td>
												<td class="px-4 py-3 hidden md:table-cell"><Skeleton class="h-4 w-48 rounded" /></td>
												<td class="px-4 py-3 text-right"><Skeleton class="h-4 w-16 rounded ml-auto" /></td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{:else if volumes.isError}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center">
							<AlertCircle class="size-8 text-red-500 opacity-60" />
							<span class="text-sm text-muted-foreground">Failed to load volumes.</span>
							<Button variant="outline" size="sm" onclick={() => volumes.refetch()}>Retry</Button>
						</div>
					{:else if volumes.data?.length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-20 text-center text-sm text-muted-foreground">
							<HardDrive class="size-8 opacity-40" />
							<span>No volumes found.</span>
						</div>
					{:else}
						<div class="rounded-xl border">
							<div class="overflow-x-auto">
								<table class="w-full text-sm">
									<thead>
										<tr class="border-b bg-muted/30">
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Name</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground">Driver</th>
											<th class="text-left font-medium px-4 py-3 text-muted-foreground hidden md:table-cell">Mountpoint</th>
											<th class="text-right font-medium px-4 py-3 text-muted-foreground">Size</th>
										</tr>
									</thead>
									<tbody class="divide-y">
										{#each volumes.data as vol (vol.volumeId)}
											<tr class="hover:bg-muted/40 transition-colors">
												<td class="px-4 py-3 font-medium">{vol.name}</td>
												<td class="px-4 py-3"><span class="font-mono text-xs bg-muted px-1.5 py-0.5 rounded">{vol.driver}</span></td>
												<td class="px-4 py-3 text-muted-foreground font-mono text-xs hidden md:table-cell truncate max-w-[320px]">{vol.mountpoint}</td>
												<td class="px-4 py-3 text-right tabular-nums">{vol.size}</td>
											</tr>
										{/each}
									</tbody>
								</table>
							</div>
						</div>
					{/if}
				{/if}
			</div>
		</div>
	</Card>
</div>
