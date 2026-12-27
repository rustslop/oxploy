import { describe, expect, it } from "vitest";
import type { OverviewService } from "$lib/api/client";
import { filterServices, noFilter, paginate, serviceHref } from "../overview-services";

const row = (over: Partial<OverviewService>): OverviewService => ({
	id: "a1",
	service_type: "application",
	name: "Web",
	app_name: "web-x1",
	status: "done",
	created_at: "2026-01-01T00:00:00Z",
	project_id: "p1",
	project_name: "Shop",
	environment_id: "e1",
	environment_name: "production",
	...over,
});

describe("cross-project services", () => {
	const rows = [
		row({}),
		row({ id: "d1", service_type: "postgres", name: "Orders", app_name: "orders-y", status: "idle", project_id: "p2", project_name: "Billing" }),
	];

	it("filters by text, type, status and project", () => {
		const ids = (filter: Partial<typeof noFilter>) =>
			filterServices(rows, { ...noFilter, ...filter }).map((r) => r.id);
		expect(ids({})).toEqual(["a1", "d1"]);
		expect(ids({ search: " billing " })).toEqual(["d1"]);
		expect(ids({ type: "application" })).toEqual(["a1"]);
		expect(ids({ status: "idle" })).toEqual(["d1"]);
		expect(ids({ projectId: "p1", search: "orders" })).toEqual([]);
	});

	it("pages and keeps the page inside the range", () => {
		const many = Array.from({ length: 7 }, (_, i) => i);
		expect(paginate(many, 2, 3)).toEqual({ rows: [3, 4, 5], page: 2, pages: 3 });
		expect(paginate(many, 9, 3)).toEqual({ rows: [6], page: 3, pages: 3 });
		expect(paginate([], 2, 3)).toEqual({ rows: [], page: 1, pages: 1 });
	});

	it("links a row to its detail page", () => {
		expect(serviceHref(rows[1])).toBe("/dashboard/project/p2/environment/e1/postgres/d1");
	});
});
