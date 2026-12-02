import assert from "node:assert/strict";
import test from "node:test";

import { deepMergeTranslations } from "../../src/mod/i18n/merge.ts";
import { findTranslationKeyCollisions } from "../../../../scripts/check-mod-i18n.mjs";

test("deepMergeTranslations merges nested mod keys without clobbering sibling upstream keys", () => {
  const base = {
    navigation: { live: "Live", settings: "Settings" },
    settings: {
      translation: {
        backends: { api: "API", plamo_local: "Local PLaMo" },
      },
    },
  };
  const patch = {
    navigation: { speakers: "Speakers" },
    settings: {
      translation: {
        backends: { opus_mt_local: "OPUS-MT", hy_mt_local: "HY-MT1.5" },
      },
    },
    oscRelay: { pill: "OSC Relay" },
  };
  assert.deepEqual(deepMergeTranslations(base, patch), {
    navigation: { live: "Live", settings: "Settings", speakers: "Speakers" },
    settings: {
      translation: {
        backends: {
          api: "API",
          plamo_local: "Local PLaMo",
          opus_mt_local: "OPUS-MT",
          hy_mt_local: "HY-MT1.5",
        },
      },
    },
    oscRelay: { pill: "OSC Relay" },
  });
});

test("findTranslationKeyCollisions detects exact and parent-child prefix collisions", () => {
  const upstream = ["a.b.c", "x.y"];
  assert.deepEqual(
    findTranslationKeyCollisions(upstream, ["a.b.d", "x.z", "brandNew.key"]),
    [],
  );
  const collisions = findTranslationKeyCollisions(upstream, ["x.y", "a.b", "x.y.z"]);
  assert.equal(collisions.length, 3);
  assert.match(collisions[0], /collides with an upstream translation key/);
  assert.match(collisions[1], /collides with an upstream object branch/);
  assert.match(collisions[2], /nests under upstream leaf key/);
});
