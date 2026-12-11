@group(0) @binding(SCAN_VIEW) var<storage, read> view: array<View>;
@group(0) @binding(SCAN_COUNTS) var<storage, read_write> counts: array<atomic<u32>>;
@group(0) @binding(SCAN_RANGES) var<storage, read_write> ranges: array<u32>;
@group(0) @binding(SCAN_RESERVED) var<storage, read_write> reserved: array<atomic<u32>>;

var<workgroup> tally: array<u32, WORKGROUP>;
var<workgroup> carried: u32;

@compute @workgroup_size(WORKGROUP)
fn compute(@builtin(local_invocation_index) lid: u32) {
    let held = view[0u];
    let clusters = held.cluster_x * held.cluster_y * LIGHT_SLICES;
    if clusters == 0u {
        return;
    }
    var owned = 0u;
    for (var at = lid; at < clusters; at = at + WORKGROUP) {
        owned = owned + atomicLoad(&counts[at]);
    }
    tally[lid] = owned;
    workgroupBarrier();
    scan(lid);
    if lid == 0u {
        let total = tally[WORKGROUP - 1u];
        carried = 0u;
        if total > 0u {
            carried = atomicAdd(&reserved[0], total);
        }
    }
    workgroupBarrier();
    var chunk = 0u;
    loop {
        let start = chunk * WORKGROUP;
        if start >= clusters {
            break;
        }
        let at = start + lid;
        var value = 0u;
        if at < clusters {
            value = atomicLoad(&counts[at]);
        }
        tally[lid] = value;
        workgroupBarrier();
        scan(lid);
        let base = carried + tally[lid] - value;
        if at < clusters {
            atomicStore(&counts[at], 0u);
            let room = CLUSTER_ARENA_WORDS - min(base, CLUSTER_ARENA_WORDS);
            ranges[at * CLUSTER_RANGE_WORDS] = base;
            ranges[at * CLUSTER_RANGE_WORDS + 1u] = min(value, room);
        }
        workgroupBarrier();
        if lid == WORKGROUP - 1u {
            carried = carried + tally[WORKGROUP - 1u];
        }
        workgroupBarrier();
        chunk = chunk + 1u;
    }
}

fn scan(lid: u32) {
    var offset = 1u;
    loop {
        if offset >= WORKGROUP {
            break;
        }
        var held = 0u;
        if lid >= offset {
            held = tally[lid - offset];
        }
        workgroupBarrier();
        tally[lid] = tally[lid] + held;
        workgroupBarrier();
        offset = offset * 2u;
    }
}
