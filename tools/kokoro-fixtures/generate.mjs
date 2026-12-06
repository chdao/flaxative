// Writes fixtures/kokoro/phonemes.json: the fork's Kokoro text pipeline (KokoroTtsPhonemes.ts,
// copied) over the inputs of the read aloud spec §11.1, with the fork's `phonemizer` 1.2.1, for
// en-us and en-gb. Run by hand (README.md):
//
//   node --experimental-strip-types tools/kokoro-fixtures/generate.mjs <path to phonemizer.js>
import {writeFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';
import {chunkPhonemes, normaliseText, phonemesToTokens, textToPhonemes} from './KokoroTtsPhonemes.ts';

const phonemizerPath = process.argv[2];
if (!phonemizerPath) throw new Error('usage: generate.mjs <path to phonemizer/dist/phonemizer.js>');
const {phonemize} = await import(pathToFileURL(phonemizerPath).href);

const PARAGRAPH =
	'The quick brown fox jumps over the lazy dog, again and again, because nobody told it to stop. ' +
	'Meanwhile, the dog sleeps on: it has seen foxes before, and it will see them again tomorrow. ' +
	'In the village, people gather in the square to talk about the weather, the harvest, and the ' +
	'strange lights they saw over the hills last night; some say it was a plane, others a comet, ' +
	'and old Margaret insists it was her late husband waving from the sky. The children laugh and ' +
	'run between the stalls, the baker shouts his prices, and the church bell rings twelve times. ' +
	'Nobody notices the fox, sitting quietly by the well, watching everything with great interest.';

export const INPUTS = [
	'$1', '$3.50', '£2.01',
	'1985', '2000s', '10:05', '9:00',
	'It costs 3.14 now.', 'Pages 1-2 only.',
	'Dr. Smith met Mr. Jones and Mrs. Brown.',
	'yeah', 'The U.S.A. is big.', "The CEO's car.", 'Kokoro', 'ninety', 'nineteen ninety nine',
	'He said "hello" (quietly) — then left…',
	'Hello there.',
	PARAGRAPH,
	'I love it 😀🎉 so much!',
	"Doc, I'm from the future. I came here in a time machine that you invented. Now, I need your help to get back to the year 1985.",
];

const fixtures = [];
for (const text of INPUTS) {
	for (const language of ['en-us', 'en-gb']) {
		const phonemes = await textToPhonemes(text, language, phonemize);
		const chunks = chunkPhonemes(phonemes);
		fixtures.push({
			text,
			language,
			normalized: normaliseText(text),
			phonemes,
			chunks,
			tokens: chunks.map(phonemesToTokens),
		});
	}
}
const out = new URL('../../fixtures/kokoro/phonemes.json', import.meta.url);
writeFileSync(out, `${JSON.stringify({fixtures}, null, '\t')}\n`);
console.log(`wrote ${fixtures.length} fixtures to ${out.pathname}`);
