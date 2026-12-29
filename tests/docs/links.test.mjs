import assert from "node:assert/strict";
import test from "node:test";
import { checkLinks } from "./links.mjs";

function fixture(markdown) {
  return checkLinks(
    new Map([
      ["README.md", "# Start\n" + markdown],
      [
        "docs/Guide one.md",
        "# Use `Foo`!\n## Use Foo\n[Back](../README.md#start)",
      ],
      ["docs/picture.png", ""],
    ]),
  );
}

test("relative paths, duplicate headings, reference links, images and code", () => {
  const result = fixture(`
    [Ignore](missing)

[Guide][ref] [Folder](docs/) ![Image](docs/picture.png) [Top](#start)

[ref]: docs/Guide%20one.md?view=1#use-foo-1

[External](https://example.org/) \`[Ignore](missing)\`

~~~
[Ignore](missing)
~~~
`);
  assert.deepEqual(result, { pages: 2, links: 5, errors: [] });
});

test("flag moved files, case mismatches, escaping paths and broken fragments", () => {
  const { errors } = fixture(
    [
      "[Missing](gone.md)",
      "[Case](Readme.md)",
      "![Escape](../picture.png)",
      "[Heading](docs/Guide%20one.md#use-foo-2)",
    ].join("\n\n"),
  );
  assert.equal(errors.length, 4);
  assert.match(errors[0], /README.md:2 gone.md/);
  assert.match(errors[3], /missing heading/);
});

test("table cells identify the failing row", () => {
  const result = fixture("| Guide |\n| --- |\n| [See](#missing) |");
  assert.match(result.errors[0], /README.md:4 #missing/);
});
