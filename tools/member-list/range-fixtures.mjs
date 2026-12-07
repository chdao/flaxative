// Writes fixtures/member_list/ranges/*.json: the member list subscription ranges the original
// web client computes, which `crates/flaxative-core/tests/member_list_ranges.rs` compares with
// `flaxative_core::member_list::ranges`. Run by hand, never by CI (README.md):
//
//   node tools/member-list/range-fixtures.mjs
//
// The functions below are copied line for line from the fork's web client at `ba98441b4`
// (AGPL-3.0-or-later), with their TypeScript types removed:
// - `fluxer_app/src/features/member/utils/MemberListRangeUtils.ts`: `resolveVisibleRowBounds`,
//   `normalizeMemberListRanges`, `buildMemberListRangeWindow` and their helpers;
// - `fluxer_app/src/features/member/utils/MemberListLayout.ts`: `buildMemberListLayout`,
//   `getTotalRowsFromLayout`, `buildMemberListRowOffsets` (the offset table the row-offset
//   branch of `resolveVisibleRowBounds` reads);
// - `fluxer_app/src/features/channel/components/pickers/shared/PickerRowLayout.ts`:
//   `findRowForOffset`;
// - `packages/constants/src/GatewayConstants.ts`: the `MEMBER_LIST_RANGE_*` constants.
//
// The composition is `commitRangeUpdate` (`ChannelMembers.tsx:279-316`):
// `normalizeMemberListRanges([RESIDENT_SUBSCRIPTION_RANGE, ...buildMemberListRangeWindow(..)])`
// with `overscanPages: 0`, except for the total, which is passed as it is (spec §6.2: an unknown
// total and a total of 0 both give `[[0, 99]]`; `ChannelMembers` turns 0 into `undefined`).
import {mkdirSync, readdirSync, rmSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';

// --- GatewayConstants.ts ---------------------------------------------------------------------
const MEMBER_LIST_RANGE_MAX_END = 100000;
const MEMBER_LIST_RANGE_MAX_SPAN = 99;
const MEMBER_LIST_RANGE_PAGE_SIZE = MEMBER_LIST_RANGE_MAX_SPAN + 1;
const MEMBER_LIST_RANGE_WINDOW_OVERSCAN_PAGES = 1;

// --- ChannelMembers.tsx ----------------------------------------------------------------------
const MEMBER_LIST_ITEM_HEIGHT_PX = 44;
const MEMBER_LIST_GROUP_HEADER_HEIGHT_PX = 32;
const SUBSCRIPTION_OVERSCAN_PAGES = 0;
const RESIDENT_SUBSCRIPTION_RANGE = [0, 99];

// --- PickerRowLayout.ts ----------------------------------------------------------------------
function findRowForOffset(rowOffsets, pixel) {
	const lastRow = rowOffsets.length - 2;
	if (lastRow < 0 || pixel <= 0) {
		return 0;
	}
	if (pixel >= rowOffsets[lastRow + 1]) {
		return lastRow;
	}
	let low = 0;
	let high = lastRow;
	while (low < high) {
		const mid = (low + high + 1) >> 1;
		if (rowOffsets[mid] <= pixel) {
			low = mid;
		} else {
			high = mid - 1;
		}
	}
	return low;
}

// --- MemberListLayout.ts ---------------------------------------------------------------------
function buildMemberListLayout(groups) {
	const layouts = [];
	let rowIndex = 0;
	let memberIndex = 0;
	for (const group of groups) {
		const effectiveCount = Math.max(0, group.count);
		if (effectiveCount === 0) {
			continue;
		}
		const headerRowIndex = rowIndex;
		const memberStartIndex = memberIndex;
		const memberEndIndex = memberIndex + effectiveCount - 1;
		const rowEndIndex = headerRowIndex + effectiveCount;
		layouts.push({
			id: group.id,
			count: effectiveCount,
			headerRowIndex,
			memberStartIndex,
			memberEndIndex,
			rowEndIndex,
		});
		rowIndex = rowEndIndex + 1;
		memberIndex = memberEndIndex + 1;
	}
	return layouts;
}

function getTotalRowsFromLayout(layouts) {
	if (layouts.length === 0) {
		return 0;
	}
	return layouts[layouts.length - 1].rowEndIndex + 1;
}

function buildMemberListRowOffsets(layouts, totalRows, {memberHeight, headerHeight}) {
	const safeTotalRows = Math.max(0, Math.floor(totalRows));
	const offsets = new Array(safeTotalRows + 1);
	offsets[0] = 0;
	if (safeTotalRows === 0) {
		return offsets;
	}
	let rowIndex = 0;
	let runningOffset = 0;
	for (const layout of layouts) {
		if (rowIndex >= safeTotalRows) {
			break;
		}
		while (rowIndex < layout.headerRowIndex && rowIndex < safeTotalRows) {
			runningOffset += memberHeight;
			rowIndex += 1;
			offsets[rowIndex] = runningOffset;
		}
		if (rowIndex === layout.headerRowIndex && rowIndex < safeTotalRows) {
			runningOffset += headerHeight;
			rowIndex += 1;
			offsets[rowIndex] = runningOffset;
		}
		const lastMemberRow = Math.min(layout.rowEndIndex, safeTotalRows - 1);
		while (rowIndex <= lastMemberRow) {
			runningOffset += memberHeight;
			rowIndex += 1;
			offsets[rowIndex] = runningOffset;
		}
	}
	while (rowIndex < safeTotalRows) {
		runningOffset += memberHeight;
		rowIndex += 1;
		offsets[rowIndex] = runningOffset;
	}
	return offsets;
}

// --- MemberListRangeUtils.ts -----------------------------------------------------------------
const MEMBER_LIST_RANGE_MAX_RANGES = 10;

function resolveVisibleRowBounds(options) {
	const {scrollTop, clientHeight, rowHeight, bufferRows, rowOffsets} = options;
	if (rowOffsets != null && rowOffsets.length >= 2) {
		const visibleStart = findRowForOffset(rowOffsets, scrollTop);
		const visibleEnd = findRowForOffset(rowOffsets, scrollTop + clientHeight);
		const startIndex = Math.max(0, visibleStart - bufferRows);
		const unclampedEnd = Math.max(startIndex, visibleEnd + bufferRows);
		return {startIndex, unclampedEnd};
	}
	const startIndex = Math.max(0, Math.floor(scrollTop / rowHeight) - bufferRows);
	const unclampedEnd = Math.max(startIndex, Math.ceil((scrollTop + clientHeight) / rowHeight) + bufferRows);
	return {startIndex, unclampedEnd};
}

function normalizeMemberListRanges(inputRanges) {
	if (inputRanges.length === 0) {
		return asNormalizedMemberListRanges([]);
	}
	if (inputRanges.length === 1) {
		const sanitizedRange = sanitizeMemberListRange(inputRanges[0]);
		return sanitizedRange ? splitMemberListRangeBySpan(sanitizedRange) : asNormalizedMemberListRanges([]);
	}
	const sanitizedRanges = [];
	for (const range of inputRanges) {
		const sanitizedRange = sanitizeMemberListRange(range);
		if (sanitizedRange) {
			sanitizedRanges.push(sanitizedRange);
		}
	}
	if (sanitizedRanges.length === 0) {
		return asNormalizedMemberListRanges([]);
	}
	sanitizedRanges.sort(([leftStart], [rightStart]) => leftStart - rightStart);
	const normalizedRanges = [];
	let [currentStart, currentEnd] = sanitizedRanges[0];
	for (let index = 1; index < sanitizedRanges.length; index += 1) {
		const [start, end] = sanitizedRanges[index];
		if (start <= currentEnd + 1) {
			currentEnd = Math.max(currentEnd, end);
			continue;
		}
		pushMemberListRangeBySpan(normalizedRanges, currentStart, currentEnd);
		currentStart = start;
		currentEnd = end;
	}
	pushMemberListRangeBySpan(normalizedRanges, currentStart, currentEnd);
	return asNormalizedMemberListRanges(normalizedRanges);
}

function buildMemberListRangeWindow(options) {
	const {rowHeight, totalRows, rowOffsets} = options;
	const overscanPages = Math.max(0, Math.floor(options.overscanPages ?? MEMBER_LIST_RANGE_WINDOW_OVERSCAN_PAGES));
	const hasRowOffsets = rowOffsets != null && rowOffsets.length >= 2;
	if (!hasRowOffsets && rowHeight <= 0) {
		return asNormalizedMemberListRanges([[0, MEMBER_LIST_RANGE_MAX_SPAN]]);
	}
	const {startIndex, unclampedEnd} = resolveVisibleRowBounds(options);
	const safeTotalRows = totalRows != null && Number.isFinite(totalRows) ? Math.max(0, Math.floor(totalRows)) : null;
	if (safeTotalRows === 0) {
		return asNormalizedMemberListRanges([]);
	}
	const endIndex = safeTotalRows != null ? Math.min(unclampedEnd, safeTotalRows - 1) : unclampedEnd;
	const firstVisiblePage = Math.floor(startIndex / MEMBER_LIST_RANGE_PAGE_SIZE);
	const lastVisiblePage = Math.floor(endIndex / MEMBER_LIST_RANGE_PAGE_SIZE);
	let firstPage = Math.max(0, firstVisiblePage - overscanPages);
	let lastPage = Math.max(firstPage, lastVisiblePage + overscanPages);
	if (safeTotalRows != null) {
		const maxPage = Math.floor((safeTotalRows - 1) / MEMBER_LIST_RANGE_PAGE_SIZE);
		firstPage = Math.min(firstPage, maxPage);
		lastPage = Math.min(lastPage, maxPage);
	}
	const ranges = [];
	if (firstPage > 0) {
		ranges.push([0, MEMBER_LIST_RANGE_MAX_SPAN]);
	}
	for (let page = firstPage; page <= lastPage; page += 1) {
		const pageStart = page * MEMBER_LIST_RANGE_PAGE_SIZE;
		ranges.push([pageStart, pageStart + MEMBER_LIST_RANGE_MAX_SPAN]);
	}
	return normalizeMemberListRanges(ranges);
}

function splitMemberListRangeBySpan(range) {
	const [start, end] = range;
	const chunks = [];
	pushMemberListRangeBySpan(chunks, start, end);
	return asNormalizedMemberListRanges(chunks);
}

function pushMemberListRangeBySpan(chunks, start, end) {
	let chunkStart = start;
	while (chunkStart <= end && chunks.length < MEMBER_LIST_RANGE_MAX_RANGES) {
		const chunkEnd = Math.min(end, chunkStart + MEMBER_LIST_RANGE_MAX_SPAN);
		chunks.push([chunkStart, chunkEnd]);
		chunkStart = chunkEnd + 1;
	}
}

function sanitizeMemberListRange([start, end]) {
	if (!Number.isFinite(start) || !Number.isFinite(end)) {
		return null;
	}
	const safeStart = Math.max(0, Math.floor(start));
	if (safeStart > MEMBER_LIST_RANGE_MAX_END) {
		return null;
	}
	const safeEnd = Math.min(MEMBER_LIST_RANGE_MAX_END, Math.max(safeStart, Math.floor(end)));
	return [safeStart, safeEnd];
}

function asNormalizedMemberListRanges(ranges) {
	return ranges;
}

// --- The cases -------------------------------------------------------------------------------

// Flaxative clamps the action (D13); a case outside these limits would test the clamp, not the
// original.
const MAX_BUFFER_ROWS = 256;
const MAX_VISIBLE_SPAN = 700;

/// A list of `counts` (one group per count; `null`: a list without groups of `rows` rows), the
/// viewport from row `first` to row `last` as pixels on the original's offset table, and
/// `buffer` rows either side.
function windowCase(name, {counts, rows, first, last, buffer, total = 'list', note}) {
	if (buffer > MAX_BUFFER_ROWS || last - first + 1 > MAX_VISIBLE_SPAN) {
		throw new Error(`${name}: outside Flaxative's clamp`);
	}
	const layouts = buildMemberListLayout((counts ?? []).map((count, index) => ({id: `g${index}`, count})));
	const listRows = counts == null ? rows : getTotalRowsFromLayout(layouts);
	const rowOffsets = buildMemberListRowOffsets(layouts, listRows, {
		memberHeight: MEMBER_LIST_ITEM_HEIGHT_PX,
		headerHeight: MEMBER_LIST_GROUP_HEADER_HEIGHT_PX,
	});
	let scrollTop;
	let clientHeight;
	if (rowOffsets.length >= 2) {
		scrollTop = rowOffsets[first];
		clientHeight = rowOffsets[last] - rowOffsets[first] + 20;
		const visibleStart = findRowForOffset(rowOffsets, scrollTop);
		const visibleEnd = findRowForOffset(rowOffsets, scrollTop + clientHeight);
		if (visibleStart !== first || visibleEnd !== last) {
			throw new Error(`${name}: rows ${visibleStart}..${visibleEnd}, not ${first}..${last}`);
		}
	} else {
		scrollTop = first * MEMBER_LIST_ITEM_HEIGHT_PX;
		clientHeight = (last - first) * MEMBER_LIST_ITEM_HEIGHT_PX;
	}
	const totalRows = total === 'list' ? listRows : total;
	const ranges =
		totalRows == null
			? normalizeMemberListRanges([RESIDENT_SUBSCRIPTION_RANGE])
			: normalizeMemberListRanges([
					RESIDENT_SUBSCRIPTION_RANGE,
					...buildMemberListRangeWindow({
						scrollTop,
						clientHeight,
						rowHeight: MEMBER_LIST_ITEM_HEIGHT_PX,
						rowOffsets,
						bufferRows: buffer,
						overscanPages: SUBSCRIPTION_OVERSCAN_PAGES,
						totalRows,
					}),
				]);
	const json = {first, last, buffer, total: totalRows, ranges, groups: counts, scroll_top: scrollTop, client_height: clientHeight};
	if (note) json.note = note;
	return [`window_${name}`, json];
}

function normalizeCase(name, input) {
	return [`normalize_${name}`, {input, output: normalizeMemberListRanges(input)}];
}

const bigGroups = [3, 120, 0, 2500, 377];
const fortyGroups = Array.from({length: 40}, (_, index) => (index * 37) % 61);

const cases = [
	windowCase('top_of_a_list', {counts: [12, 3000], first: 0, last: 22, buffer: 12}),
	windowCase('one_page_down', {counts: [12, 3000], first: 110, last: 132, buffer: 12}),
	windowCase('over_a_page_boundary', {counts: [12, 3000], first: 1185, last: 1207, buffer: 12}),
	windowCase('the_last_page', {counts: [12, 3000], first: 2990, last: 3013, buffer: 12}),
	windowCase('a_total_of_zero', {counts: [], first: 0, last: 0, buffer: 12}),
	windowCase('no_total', {
		counts: [12, 3000],
		first: 1185,
		last: 1207,
		buffer: 12,
		total: null,
		note: 'spec §6.2: before a list the window is the resident range alone',
	}),
	windowCase('a_buffer_of_one', {counts: [12, 3000], first: 199, last: 199, buffer: 1}),
	windowCase('a_buffer_of_256', {counts: [12, 3000], first: 1500, last: 1520, buffer: 256}),
	windowCase('nine_pages', {counts: [5000], first: 1000, last: 1699, buffer: 100}),
	windowCase('twelve_pages', {counts: [5000], first: 1001, last: 1700, buffer: 201}),
	windowCase('fourteen_pages_cut_at_ten', {counts: [5000], first: 1050, last: 1749, buffer: 256}),
	windowCase('row_99950_past_the_end', {counts: [150000], first: 99950, last: 99972, buffer: 256}),
	windowCase('a_list_of_50_rows', {counts: [49], first: 10, last: 49, buffer: 12}),
	windowCase('one_group', {counts: [800], first: 380, last: 402, buffer: 12}),
	windowCase('three_groups', {counts: bigGroups, first: 2590, last: 2612, buffer: 12}),
	windowCase('three_groups_at_a_header', {counts: bigGroups, first: 125, last: 147, buffer: 3}),
	windowCase('forty_groups', {counts: fortyGroups, first: 600, last: 622, buffer: 12}),
	windowCase('forty_groups_at_the_end', {counts: fortyGroups, first: 1180, last: 1204, buffer: 12}),
	windowCase('without_groups', {counts: null, rows: 2000, first: 300, last: 322, buffer: 12}),
	normalizeCase('unsorted', [
		[400, 499],
		[0, 99],
		[200, 299],
	]),
	normalizeCase('overlapping', [
		[0, 99],
		[50, 180],
		[150, 260],
	]),
	normalizeCase('touching', [
		[0, 99],
		[100, 199],
		[300, 399],
		[400, 420],
	]),
	normalizeCase('a_span_of_250', [[1000, 1249]]),
	normalizeCase('an_end_past_the_limit', [
		[0, 99],
		[99950, 100200],
	]),
	normalizeCase('a_start_past_the_limit', [
		[0, 99],
		[100001, 100099],
		[100000, 100050],
	]),
	normalizeCase('fourteen_pages', Array.from({length: 14}, (_, page) => [page * 300, page * 300 + 99])),
	normalizeCase('an_end_below_its_start', [
		[0, 99],
		[505, 500],
	]),
	normalizeCase('empty', []),
	normalizeCase('one_range', [[7, 12]]),
];

const out = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'fixtures', 'member_list', 'ranges');
mkdirSync(out, {recursive: true});
for (const file of readdirSync(out)) {
	if (file.endsWith('.json')) rmSync(join(out, file));
}
for (const [name, json] of cases) {
	writeFileSync(join(out, `${name}.json`), `${JSON.stringify(json)}\n`);
}
console.log(`wrote ${cases.length} cases to ${out}`);
