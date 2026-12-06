// SPDX-License-Identifier: AGPL-3.0-or-later

// Text-to-token conversion for Kokoro, following kokoro-js (Apache-2.0): normalise the text,
// phonemise everything between punctuation with eSpeak NG, then map each phoneme to its id.
// Copied from the fork with its two imports inlined (tools/kokoro-fixtures/README.md).
const KOKORO_ESPEAK_LANGUAGE: Readonly<Record<NaturalTtsLanguage, string>> = {'en-us': 'en-us', 'en-gb': 'en'};
const NATURAL_TTS_STYLE_ROWS = 510;
type NaturalTtsLanguage = 'en-us' | 'en-gb';

// The model's character vocabulary; id 0 ('$') pads both ends of every sequence.
const VOCAB: Readonly<Record<string, number>> = Object.freeze({
	$: 0,
	';': 1,
	':': 2,
	',': 3,
	'.': 4,
	'!': 5,
	'?': 6,
	'—': 9,
	'…': 10,
	'"': 11,
	'(': 12,
	')': 13,
	'“': 14,
	'”': 15,
	' ': 16,
	'̃': 17,
	ʣ: 18,
	ʥ: 19,
	ʦ: 20,
	ʨ: 21,
	ᵝ: 22,
	ꭧ: 23,
	A: 24,
	I: 25,
	O: 31,
	Q: 33,
	S: 35,
	T: 36,
	W: 39,
	Y: 41,
	ᵊ: 42,
	a: 43,
	b: 44,
	c: 45,
	d: 46,
	e: 47,
	f: 48,
	h: 50,
	i: 51,
	j: 52,
	k: 53,
	l: 54,
	m: 55,
	n: 56,
	o: 57,
	p: 58,
	q: 59,
	r: 60,
	s: 61,
	t: 62,
	u: 63,
	v: 64,
	w: 65,
	x: 66,
	y: 67,
	z: 68,
	ɑ: 69,
	ɐ: 70,
	ɒ: 71,
	æ: 72,
	β: 75,
	ɔ: 76,
	ɕ: 77,
	ç: 78,
	ɖ: 80,
	ð: 81,
	ʤ: 82,
	ə: 83,
	ɚ: 85,
	ɛ: 86,
	ɜ: 87,
	ɟ: 90,
	ɡ: 92,
	ɥ: 99,
	ɨ: 101,
	ɪ: 102,
	ʝ: 103,
	ɯ: 110,
	ɰ: 111,
	ŋ: 112,
	ɳ: 113,
	ɲ: 114,
	ɴ: 115,
	ø: 116,
	ɸ: 118,
	θ: 119,
	œ: 120,
	ɹ: 123,
	ɾ: 125,
	ɻ: 126,
	ʁ: 128,
	ɽ: 129,
	ʂ: 130,
	ʃ: 131,
	ʈ: 132,
	ʧ: 133,
	ʊ: 135,
	ʋ: 136,
	ʌ: 138,
	ɣ: 139,
	ɤ: 140,
	χ: 142,
	ʎ: 143,
	ʒ: 147,
	ʔ: 148,
	ˈ: 156,
	ˌ: 157,
	ː: 158,
	ʰ: 162,
	ʲ: 164,
	'↓': 169,
	'→': 171,
	'↗': 172,
	'↘': 173,
	ᵻ: 177,
});
const PAD_TOKEN = 0;
// The style table has one row per sequence length, so a chunk may hold at most this many phonemes.
export const MAX_PHONEMES_PER_CHUNK = NATURAL_TTS_STYLE_ROWS - 1;

const PUNCTUATION = ';:,.!?¡¿—…"«»“”(){}[]';
const PUNCTUATION_RUN = new RegExp(`(\\s*[${PUNCTUATION.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}]+\\s*)+`, 'g');

function splitYear(text: string): string {
	if (text.includes('.')) return text;
	if (text.includes(':')) {
		const [hours, minutes] = text.split(':').map(Number);
		if (minutes === 0) return `${hours} o'clock`;
		if (minutes < 10) return `${hours} oh ${minutes}`;
		return `${hours} ${minutes}`;
	}
	const year = Number.parseInt(text.slice(0, 4), 10);
	if (year < 1100 || year % 1000 < 10) return text;
	const left = text.slice(0, 2);
	const right = Number.parseInt(text.slice(2, 4), 10);
	const suffix = text.endsWith('s') ? 's' : '';
	if (year % 1000 >= 100 && year % 1000 <= 999) {
		if (right === 0) return `${left} hundred${suffix}`;
		if (right < 10) return `${left} oh ${right}${suffix}`;
	}
	return `${left} ${right}${suffix}`;
}

function flipMoney(text: string): string {
	const unit = text[0] === '$' ? 'dollar' : 'pound';
	const amount = text.slice(1);
	if (Number.isNaN(Number(amount))) return `${amount} ${unit}s`;
	if (!amount.includes('.')) return `${amount} ${unit}${amount === '1' ? '' : 's'}`;
	const [whole, fraction] = amount.split('.');
	const cents = Number.parseInt(fraction.padEnd(2, '0'), 10);
	const centUnits = text[0] === '$' ? ['cent', 'cents'] : ['penny', 'pence'];
	const centUnit = cents === 1 ? centUnits[0] : centUnits[1];
	return `${whole} ${unit}${whole === '1' ? '' : 's'} and ${cents} ${centUnit}`;
}

function pointNumber(text: string): string {
	const [whole, fraction] = text.split('.');
	return `${whole} point ${fraction.split('').join(' ')}`;
}

function normaliseEnglish(text: string): string {
	return text
		.replace(/\bD[Rr]\.(?= [A-Z])/g, 'Doctor')
		.replace(/\b(?:Mr\.|MR\.(?= [A-Z]))/g, 'Mister')
		.replace(/\b(?:Ms\.|MS\.(?= [A-Z]))/g, 'Miss')
		.replace(/\b(?:Mrs\.|MRS\.(?= [A-Z]))/g, 'Mrs')
		.replace(/\betc\.(?! [A-Z])/gi, 'etc')
		.replace(/\b(y)eah?\b/gi, "$1e'a")
		.replace(/\d*\.\d+|\b\d{4}s?\b|(?<!:)\b(?:[1-9]|1[0-2]):[0-5]\d\b(?!:)/g, splitYear)
		.replace(/(?<=\d),(?=\d)/g, '')
		.replace(/[$£]\d+(?:\.\d+)?(?: hundred| thousand| (?:[bm]|tr)illion)*\b|[$£]\d+\.\d\d?\b/gi, flipMoney)
		.replace(/\d*\.\d+/g, pointNumber)
		.replace(/(?<=\d)-(?=\d)/g, ' to ')
		.replace(/(?<=\d)S/g, ' S')
		.replace(/(?<=[BCDFGHJ-NP-TV-Z])'?s\b/g, "'S")
		.replace(/(?<=X')S\b/g, 's')
		.replace(/(?:[A-Za-z]\.){2,} [a-z]/g, (match) => match.replace(/\./g, '-'))
		.replace(/(?<=[A-Z])\.(?=[A-Z])/gi, '-');
}

function normaliseText(text: string): string {
	const normalised = text
		.replace(/[‘’]/g, "'")
		.replace(/«/g, '“')
		.replace(/»/g, '”')
		.replace(/[“”]/g, '"')
		.replace(/\(/g, '«')
		.replace(/\)/g, '»')
		.replace(/[^\S \n]/g, ' ')
		.replace(/ {2,}/g, ' ');
	return normaliseEnglish(normalised).trim();
}

function splitOnPunctuation(text: string): Array<{punctuation: boolean; text: string}> {
	const parts: Array<{punctuation: boolean; text: string}> = [];
	let cursor = 0;
	for (const match of text.matchAll(PUNCTUATION_RUN)) {
		const index = match.index ?? 0;
		if (cursor < index) parts.push({punctuation: false, text: text.slice(cursor, index)});
		if (match[0].length > 0) parts.push({punctuation: true, text: match[0]});
		cursor = index + match[0].length;
	}
	if (cursor < text.length) parts.push({punctuation: false, text: text.slice(cursor)});
	return parts;
}

function postProcessEnglish(phonemes: string, language: NaturalTtsLanguage): string {
	let processed = phonemes
		.replace(/kəkˈoːɹoʊ/g, 'kˈoʊkəɹoʊ')
		.replace(/kəkˈɔːɹəʊ/g, 'kˈəʊkəɹəʊ')
		.replace(/ʲ/g, 'j')
		.replace(/r/g, 'ɹ')
		.replace(/x/g, 'k')
		.replace(/ɬ/g, 'l')
		.replace(/(?<=[a-zɹː])(?=hˈʌndɹɪd)/g, ' ')
		.replace(/ z(?=[;:,.!?¡¿—…"«»“” ]|$)/g, 'z');
	if (language === 'en-us') processed = processed.replace(/(?<=nˈaɪn)ti(?!ː)/g, 'di');
	return processed;
}

type Phonemize = (text: string, language: string) => Promise<Array<string>>;

export async function textToPhonemes(
	text: string,
	language: NaturalTtsLanguage,
	phonemize: Phonemize,
): Promise<string> {
	const espeakLanguage = KOKORO_ESPEAK_LANGUAGE[language];
	const parts = splitOnPunctuation(normaliseText(text));
	const phonemised = await Promise.all(
		parts.map(async (part) => (part.punctuation ? part.text : (await phonemize(part.text, espeakLanguage)).join(' '))),
	);
	const phonemes = phonemised.join('').replace(/«/g, '(').replace(/»/g, ')');
	return postProcessEnglish(phonemes, language).trim();
}

// Splits a phoneme string into pieces the model accepts, preferring word boundaries.
export function chunkPhonemes(phonemes: string): Array<string> {
	const chunks: Array<string> = [];
	let remaining = Array.from(phonemes);
	while (remaining.length > MAX_PHONEMES_PER_CHUNK) {
		let boundary = remaining.lastIndexOf(' ', MAX_PHONEMES_PER_CHUNK);
		if (boundary < MAX_PHONEMES_PER_CHUNK / 2) boundary = MAX_PHONEMES_PER_CHUNK;
		chunks.push(remaining.slice(0, boundary).join('').trim());
		remaining = remaining.slice(boundary);
	}
	const last = remaining.join('').trim();
	if (last) chunks.push(last);
	return chunks.filter((chunk) => chunk.length > 0);
}

export function phonemesToTokens(phonemes: string): Array<number> {
	const ids: Array<number> = [PAD_TOKEN];
	for (const symbol of phonemes) {
		const id = VOCAB[symbol];
		if (id !== undefined) ids.push(id);
	}
	ids.push(PAD_TOKEN);
	return ids;
}

// Added for the fixture generator: the normalised text is part of each fixture.
export {normaliseText};
