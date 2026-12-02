import assert from "node:assert/strict";
import test from "node:test";

import { deepMergeTranslations } from "../../src/mod/i18n/register.ts";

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
