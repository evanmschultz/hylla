
#### @ai-sdk/provider-utils@4.0.30  (release 2026-06-16T22:04:56.767Z, age 2158.9h)
- GHSA-866g-f22w-33x8 CVE-2026-8769 sev=LOW published=2026-05-18T00:31:37Z withdrawn=no — "@ai-sdk/provider-utils has an Uncontrolled Resource Consumption issue" — events(@ai-sdk/provider-utils): introduced=0 fixed=3.0.28 introduced=4.0.0-beta.10 fixed=4.0.33 introduced=5.0.0-beta.0 fixed=5.0.1
- latest eligible stable: 5.0.40 (2026-09-11T18:55:54.648Z); OSV at that version: []
- parent ranges → max eligible inside each: @ai-sdk/cerebras@2.0.57 "4.0.30" → 4.0.30 OSV ["GHSA-866g-f22w-33x8"]; @ai-sdk/gateway@3.0.133 "4.0.30" → 4.0.30 OSV ["GHSA-866g-f22w-33x8"]; @ai-sdk/google@3.0.83 "4.0.30" → 4.0.30 OSV ["GHSA-866g-f22w-33x8"]; @ai-sdk/groq@3.0.42 "4.0.30" → 4.0.30 OSV ["GHSA-866g-f22w-33x8"]; @ai-sdk/openai-compatible@2.0.51 "4.0.30" → 4.0.30 OSV ["GHSA-866g-f22w-33x8"]; @ai-sdk/react@3.0.209 "4.0.30" → 4.0.30 OSV ["GHSA-866g-f22w-33x8"]; ai@6.0.207 "4.0.30" → 4.0.30 OSV ["GHSA-866g-f22w-33x8"]
- chains to importer: @ai-sdk/cerebras@2.0.57[direct dependencies ^2.0.57] -> @ai-sdk/provider-utils@4.0.30 via "4.0.30" | ai@6.0.207[direct dependencies ^6.0.207] -> @ai-sdk/gateway@3.0.133 via "3.0.133" -> @ai-sdk/provider-utils@4.0.30 via "4.0.30" | @ai-sdk/google@3.0.83[direct dependencies ^3.0.83] -> @ai-sdk/provider-utils@4.0.30 via "4.0.30" | @ai-sdk/groq@3.0.42[direct dependencies ^3.0.42] -> @ai-sdk/provider-utils@4.0.30 via "4.0.30"

#### @hono/node-server@1.19.14  (release 2026-04-13T01:20:00.328Z, age 3715.7h)
- GHSA-frvp-7c67-39w9  sev=MODERATE published=2026-07-21T18:17:25Z withdrawn=no — "Node.js Adapter for Hono: Path traversal in `serve-static` on Windows via encoded backslash (`%5C`)" — events(@hono/node-server): introduced=2.0.0 fixed=2.0.5 introduced=0 fixed=1.19.15
- latest eligible stable: 2.1.1 (2026-08-14T01:14:02.732Z); OSV at that version: []
- parent ranges → max eligible inside each: @modelcontextprotocol/sdk@1.29.0 "^1.19.9" → 1.19.17 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> @hono/node-server@1.19.14 via "^1.19.9"

#### @vitest/mocker@4.1.9  (release 2026-06-15T07:22:31.447Z, age 2197.6h)
- GHSA-82fw-gwwq-j7x9 CVE-2026-84373 sev=MODERATE published=2026-09-08T20:46:45Z withdrawn=no — "Vitest: Path Traversal / Arbitrary File Read via @vitest/mocker Redirect Mock" — events(@vitest/mocker): introduced=2.1.0 fixed=4.1.11 introduced=5.0.0-beta.1 fixed=5.0.0-rc.2
- latest eligible stable: 5.0.0 (2026-09-03T12:23:33.862Z); OSV at that version: []
- parent ranges → max eligible inside each: vitest@4.1.9 "4.1.9" → 4.1.9 OSV ["GHSA-82fw-gwwq-j7x9"]
- chains to importer: vitest@4.1.9[direct devDependencies ^4.1.9] -> @vitest/mocker@4.1.9 via "4.1.9"

#### baseline-browser-mapping@2.10.35  (release 2026-06-09T16:25:27.952Z, age 2332.6h)
- GHSA-w5vr-8v7q-w6rv CVE-2026-45819 sev=MODERATE published=2026-08-13T12:31:09Z withdrawn=no — "baseline-browser-mapping process termination on invalid input causes denial of service" — events(baseline-browser-mapping): introduced=2.0.0 fixed=2.11.0
- latest eligible stable: 2.11.22 (2026-09-10T17:35:37.378Z); OSV at that version: []
- parent ranges → max eligible inside each: browserslist@4.28.2 "^2.10.12" → 2.11.22 OSV []
- chains to importer: @babel/core@7.29.7[direct devDependencies ^7.29.7] -> @babel/helper-compilation-targets@7.29.7 via "^7.29.7" -> browserslist@4.28.2 via "^4.24.0" -> baseline-browser-mapping@2.10.35 via "^2.10.12" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> browserslist@4.28.2 via "^4.26.2" -> baseline-browser-mapping@2.10.35 via "^2.10.12" | browserslist@4.28.2(cycle) -> update-browserslist-db@1.2.3 via "^1.2.3" -> browserslist@4.28.2 via ">= 4.21.0" -> baseline-browser-mapping@2.10.35 via "^2.10.12"

#### body-parser@2.2.2  (release 2026-01-07T09:38:34.589Z, age 6011.4h)
- GHSA-v422-hmwv-36x6 CVE-2026-12590 sev=LOW published=2026-07-20T23:23:26Z withdrawn=no — "body-parser vulnerable to denial of service when invalid limit value silently disables size enforcement" — events(body-parser): introduced=0 fixed=1.20.6 introduced=2.0.0 fixed=2.3.0
- latest eligible stable: 2.3.0 (2026-06-15T10:46:12.880Z); OSV at that version: []
- parent ranges → max eligible inside each: express@5.2.1 "^2.2.1" → 2.3.0 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> express@5.2.1 via "^5.2.1" -> body-parser@2.2.2 via "^2.2.1" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> express-rate-limit@8.5.2 via "^8.2.1" -> express@5.2.1 via ">= 4.11" -> body-parser@2.2.2 via "^2.2.1"

#### brace-expansion@5.0.7  (release 2026-06-29T03:47:11.352Z, age 1865.2h)
- GHSA-mh99-v99m-4gvg CVE-2026-14257 sev=HIGH published=2026-07-24T21:53:14Z withdrawn=no — "brace-expansion: DoS via unbounded expansion length causing an out-of-memory process crash" — events(brace-expansion): introduced=4.0.0 fixed=5.0.8 introduced=3.0.0 fixed=3.0.3 introduced=2.0.0 fixed=2.1.3 introduced=0 fixed=1.1.17
- GHSA-rgw5-rvv9-x895 CVE-2026-69152 sev=HIGH published=2026-08-03T16:35:32Z withdrawn=no — "brace-expansion: DoS via unbounded intermediate arrays, bypassing the CVE-2026-14257 mitigation" — events(brace-expansion): introduced=0 fixed=1.1.18 introduced=2.0.0 fixed=2.1.4 introduced=3.0.0 fixed=3.0.6 introduced=4.0.0 fixed=5.0.9
- latest eligible stable: 5.0.9 (2026-07-30T10:00:32.762Z); OSV at that version: []
- parent ranges → max eligible inside each: minimatch@10.2.5 "^5.0.5" → 5.0.9 OSV []
- chains to importer: eslint@10.4.1(cycle) -> @eslint-community/eslint-utils@4.10.1 via "^4.8.0" -> eslint@10.4.1 via "^6.0.0 || ^7.0.0 || >=8.0.0" -> @eslint/config-array@0.23.5 via "^0.23.5" -> minimatch@10.2.5 via "^10.2.4" -> brace-expansion@5.0.7 via "^5.0.5" | react-scan@0.5.7[direct devDependencies ^0.5.7] -> react-doctor@0.8.1 via "latest" -> eslint-plugin-react-hooks@7.1.1 via "^7.1.1" -> eslint@10.4.1 via "^3.0.0 || ^4.0.0 || ^5.0.0 || ^6.0.0 || ^7.0.0 || ^8.0.0-0 || ^9.0.0 || ^10.0.0" -> @eslint/config-array@0.23.5 via "^0.23.5" -> minimatch@10.2.5 via "^10.2.4" -> brace-expansion@5.0.7 via "^5.0.5" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> ts-morph@26.0.0 via "^26.0.0" -> @ts-morph/common@0.27.0 via "~0.27.0" -> minimatch@10.2.5 via "^10.0.1" -> brace-expansion@5.0.7 via "^5.0.5" | react-scan@0.5.7[direct devDependencies ^0.5.7] -> react-doctor@0.8.1 via "latest" -> deslop-js@0.8.1 via "0.8.1" -> minimatch@10.2.5 via "^10.2.5" -> brace-expansion@5.0.7 via "^5.0.5"

#### browserslist@4.28.2  (release 2026-03-31T10:24:52.545Z, age 4018.6h)
- GHSA-73wf-gq98-2v4g CVE-2026-73088 sev=HIGH published=2026-09-01T16:41:54Z withdrawn=no — "Browserslist: Uncaught crash / prototype write via untrusted browserslist-stats.json custom stats (normalizeStats)" — events(browserslist): introduced=0 fixed=4.28.7
- GHSA-c83g-rgw3-j3cx CVE-2026-73089 sev=HIGH published=2026-09-01T16:42:13Z withdrawn=no — "Browserslist: Unbounded memory growth (no cache eviction) via distinct query results, leading to eventual OOM" — events(browserslist): introduced=0 fixed=4.28.7
- latest eligible stable: 4.28.9 (2026-09-04T13:39:02.361Z); OSV at that version: []
- parent ranges → max eligible inside each: @babel/helper-compilation-targets@7.29.7 "^4.24.0" → 4.28.9 OSV []; shadcn@4.11.0 "^4.26.2" → 4.28.9 OSV []; update-browserslist-db@1.2.3 ">= 4.21.0" → 4.28.9 OSV []
- chains to importer: @babel/core@7.29.7[direct devDependencies ^7.29.7] -> @babel/helper-compilation-targets@7.29.7 via "^7.29.7" -> browserslist@4.28.2 via "^4.24.0" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> browserslist@4.28.2 via "^4.26.2" | browserslist@4.28.2(cycle) -> update-browserslist-db@1.2.3 via "^1.2.3" -> browserslist@4.28.2 via ">= 4.21.0"

#### fast-uri@3.1.2  (release 2026-05-05T08:31:31.849Z, age 3180.5h)
- GHSA-4c8g-83qw-93j6 CVE-2026-13676 sev=HIGH published=2026-07-21T19:03:11Z withdrawn=no — "fast-uri vulnerable to host confusion via failed IDN canonicalization" — events(fast-uri): introduced=4.0.0 fixed=4.0.1 introduced=3.0.0 fixed=3.1.3 introduced=2.3.1 fixed=2.4.2
- GHSA-7p8r-x3mc-p8w7 CVE-2026-18446 sev=HIGH published=2026-08-03T19:16:43Z withdrawn=no — "fast-uri vulnerable to host confusion via backslash authority introducer" — events(fast-uri): introduced=0 fixed=2.4.4 introduced=3.0.0 fixed=3.1.5 introduced=4.0.0 fixed=4.1.2
- GHSA-f65p-4m7j-42xc CVE-2026-75975 sev=HIGH published=2026-09-02T15:43:30Z withdrawn=no — "fast-uri vulnerable to server-side request forgery via malformed IPv6 normalization" — events(fast-uri): introduced=2.3.1 fixed=2.4.5 introduced=3.0.0 fixed=3.1.6 introduced=4.0.0 fixed=4.1.3
- GHSA-fph4-wmhf-6fwf CVE-2026-75899 sev=HIGH published=2026-09-02T15:42:39Z withdrawn=no — "fast-uri vulnerable to server-side request forgery via repeated hostname percent-decoding" — events(fast-uri): introduced=2.4.1 fixed=2.4.5 introduced=3.1.2 fixed=3.1.6 introduced=4.0.0 fixed=4.1.3
- GHSA-jqff-g426-hqxp CVE-2026-76172 sev=HIGH published=2026-09-02T15:41:53Z withdrawn=no — "fast-uri vulnerable to host confusion via percent-encoded scheme normalization" — events(fast-uri): introduced=2.3.1 fixed=2.4.5 introduced=3.0.0 fixed=3.1.6 introduced=4.0.0 fixed=4.1.3
- GHSA-v2hh-gcrm-f6hx CVE-2026-16221 sev=HIGH published=2026-07-21T22:08:28Z withdrawn=no — "fast-uri vulnerable to host confusion via literal backslash authority delimiter" — events(fast-uri): introduced=2.3.1 fixed=2.4.3 introduced=3.0.0 fixed=3.1.4 introduced=4.0.0 fixed=4.1.1
- latest eligible stable: 4.1.4 (2026-09-02T11:07:44.919Z); OSV at that version: []
- parent ranges → max eligible inside each: ajv@8.20.0 "^3.0.1" → 3.1.7 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> ajv@8.20.0 via "^8.17.1" -> fast-uri@3.1.2 via "^3.0.1" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> ajv-formats@3.0.1 via "^3.0.1" -> ajv@8.20.0 via "^8.0.0" -> fast-uri@3.1.2 via "^3.0.1" | react-scan@0.5.7[direct devDependencies ^0.5.7] -> react-doctor@0.8.1 via "latest" -> conf@15.1.0 via "^15.1.0" -> ajv-formats@3.0.1 via "^3.0.1" -> ajv@8.20.0 via "^8.0.0" -> fast-uri@3.1.2 via "^3.0.1" | react-scan@0.5.7[direct devDependencies ^0.5.7] -> react-doctor@0.8.1 via "latest" -> conf@15.1.0 via "^15.1.0" -> ajv@8.20.0 via "^8.17.1" -> fast-uri@3.1.2 via "^3.0.1"

#### hono@4.12.25  (release 2026-06-09T03:28:50.819Z, age 2345.5h)
- GHSA-54fx-42gc-7vw4 CVE-2026-71848 sev=MODERATE published=2026-08-07T18:36:31Z withdrawn=no — "Hono: Algorithmic Complexity DoS in Language Middleware" — events(hono): introduced=4.12.0 fixed=4.12.34
- GHSA-79qm-7rj5-m7r9 CVE-2026-71849 sev=LOW published=2026-08-07T18:38:48Z withdrawn=no — "Hono: Proxy Helper does not remove response headers listed in the `Connection` header" — events(hono): introduced=4.7.0 fixed=4.12.34
- GHSA-8j4g-w8fx-2239 CVE-2026-69207 sev=MODERATE published=2026-08-03T20:23:30Z withdrawn=no — "Hono: ReDoS in CORS middleware via Access-Control-Request-Headers" — events(hono): introduced=0 fixed=4.12.34
- GHSA-crvj-82cr-hjcx CVE-2026-84363 sev=MODERATE published=2026-09-08T21:22:50Z withdrawn=no — "Hono: Query parser reads parameters after the URL fragment, causing cache-key and proxy interpretation differentials" — events(hono): introduced=0 fixed=4.13.5
- GHSA-f23p-vx2j-j53r CVE-2026-71850 sev=MODERATE published=2026-08-07T18:42:01Z withdrawn=no — "Hono: `memo()` retains SSR output across requests, leading to cross-user data disclosure" — events(hono): introduced=3.8.0 fixed=4.12.34
- GHSA-g6gw-c38x-mqfc CVE-2026-84364 sev=MODERATE published=2026-09-08T21:23:02Z withdrawn=no — "Hono: Unbounded dot-notation nesting in `parseBody()` can cause memory exhaustion" — events(hono): introduced=0 fixed=4.13.5
- GHSA-gqvv-2mrq-wpjv CVE-2026-84365 sev=MODERATE published=2026-09-08T21:23:51Z withdrawn=no — "Hono: Incomplete fix for CVE-2026-39408: `toSSG()` still writes files outside the output directory" — events(hono): introduced=0 fixed=4.13.5
- GHSA-hvrm-45r6-mjfj CVE-2026-59896 sev=MODERATE published=2026-07-21T18:34:19Z withdrawn=no — "hono/jsx does not isolate context per request, leading to cross-request data disclosure" — events(hono): introduced=4.11.8 fixed=4.12.27
- GHSA-w62v-xxxg-mg59 CVE-2026-59895 sev=MODERATE published=2026-07-21T18:33:50Z withdrawn=no — "Hono: Server-Side XSS via JSX Escaping Bypass in cx() Utility" — events(hono): introduced=4.0.0 fixed=4.12.27
- GHSA-xgm2-5f3f-mvvc CVE-2026-59897 sev=MODERATE published=2026-07-21T18:18:13Z withdrawn=no — "Hono: API Gateway v1 adapter can drop a distinct repeated request header value during de-duplication" — events(hono): introduced=4.3.3 fixed=4.12.27
- latest eligible stable: 4.13.7 (2026-09-04T19:18:07.204Z); OSV at that version: []
- parent ranges → max eligible inside each: @hono/node-server@1.19.14 "^4" → 4.13.7 OSV []; @modelcontextprotocol/sdk@1.29.0 "^4.11.4" → 4.13.7 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> @hono/node-server@1.19.14 via "^1.19.9" -> hono@4.12.25 via "^4" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> hono@4.12.25 via "^4.11.4"

#### ip-address@10.2.0  (release 2026-05-01T06:34:05.804Z, age 3278.4h)
- GHSA-22jq-vg5j-6vgg CVE-2026-54272 sev=MODERATE published=2026-08-03T19:52:33Z withdrawn=no — "ip-address: misclassification of IPv4-mapped/NAT64 IPv6 addresses can bypass SSRF and trust-boundary checks" — events(ip-address): introduced=10.1.1 fixed=10.2.1
- GHSA-4xrf-jv44-h6hh CVE-2026-69198 sev=MODERATE published=2026-08-03T19:59:33Z withdrawn=no — "ip-address: a CIDR suffix on the parsed address suppresses special-use classification and can bypass SSRF and trust-boundary checks" — events(ip-address): introduced=10.1.1 fixed=10.2.2
- GHSA-mwp4-54f8-5fhr CVE-2026-69192 sev=HIGH published=2026-08-03T19:59:44Z withdrawn=no — "ip-address: Address4 decodes leading-zero octets as decimal while resolvers decode them as octal, allowing SSRF and trust-boundary bypass" — events(ip-address): introduced=0 fixed=10.3.1
- latest eligible stable: 10.7.0 (2026-08-29T04:29:26.113Z); OSV at that version: []
- parent ranges → max eligible inside each: express-rate-limit@8.5.2 "^10.2.0" → 10.7.0 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> express-rate-limit@8.5.2 via "^8.2.1" -> ip-address@10.2.0 via "^10.2.0"

#### js-yaml@4.2.0  (release 2026-05-31T22:17:13.783Z, age 2542.7h)
- GHSA-2883-xcg3-v3hh CVE-2026-84375 sev=HIGH published=2026-09-08T21:24:51Z withdrawn=no — "js-yaml: maxTotalMergeKeys does not limit CPU use for empty merge sources" — events(js-yaml): introduced=4.0.0 fixed=4.3.2 introduced=3.0.0 fixed=3.15.2
- GHSA-52cp-r559-cp3m CVE-2026-59869 sev=HIGH published=2026-07-20T21:19:09Z withdrawn=no — "js-yaml: YAML merge-key chains can force quadratic CPU consumption" — events(js-yaml): introduced=3.0.0 fixed=3.15.0 introduced=4.0.0 fixed=4.3.0
- GHSA-5p4m-2wfm-xmqj  sev=HIGH published=2026-08-06T20:27:32Z withdrawn=no — "JS-YAML: Quadratic CPU consumption in !!omap resolution (3.x and 4.x) — CVE-2026-59870 fix not backported" — events(js-yaml): introduced=4.0.0 fixed=4.3.1 introduced=3.0.0 fixed=3.15.1
- latest eligible stable: 5.4.1 (2026-08-26T19:31:37.034Z); OSV at that version: []
- parent ranges → max eligible inside each: cosmiconfig@9.0.2 "^4.1.0" → 4.3.2 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> cosmiconfig@9.0.2 via "^9.0.0" -> js-yaml@4.2.0 via "^4.1.0"

#### nanoid@3.3.12  (release 2026-04-30T22:04:14.515Z, age 3286.9h)
- GHSA-28wg-ghj8-5hjv CVE-2026-67214 sev=HIGH published=2026-07-29T15:31:12Z withdrawn=no — "nanoid: non-secure generators can loop indefinitely with negative size" — events(nanoid): introduced=0 fixed=3.3.16 introduced=4.0.0 fixed=5.1.16
- GHSA-2v37-7h3g-55p8 CVE-2026-67213 sev=HIGH published=2026-07-29T15:31:12Z withdrawn=no — "nanoid: custom generators can loop indefinitely when size is zero" — events(nanoid): introduced=0 fixed=3.3.18 introduced=4.0.0 fixed=5.1.6
- latest eligible stable: 6.0.1 (2026-08-03T10:59:07.795Z); OSV at that version: []
- parent ranges → max eligible inside each: postcss@8.5.15 "^3.3.12" → 3.3.19 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> postcss@8.5.15 via "^8.5.6" -> nanoid@3.3.12 via "^3.3.12" | vite@8.0.16[direct devDependencies ^8.0.16] -> postcss@8.5.15 via "^8.5.15" -> nanoid@3.3.12 via "^3.3.12"

#### postcss-selector-parser@7.1.2  (release 2026-06-09T07:40:08.836Z, age 2341.3h)
- GHSA-w9m9-85wc-3x92 CVE-2026-9358 sev=LOW published=2026-05-26T13:30:30Z withdrawn=no — "postcss-selector-parser allows denial of service through uncontrolled AST recursion" — events(postcss-selector-parser): introduced=6.1.0 fixed=6.1.3 introduced=7.1.0 fixed=7.1.3
- latest eligible stable: 7.1.6 (2026-09-03T08:59:01.963Z); OSV at that version: []
- parent ranges → max eligible inside each: shadcn@4.11.0 "^7.1.0" → 7.1.6 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> postcss-selector-parser@7.1.2 via "^7.1.0"

#### postcss@8.5.15  (release 2026-05-19T09:51:29.843Z, age 2843.1h)
- GHSA-fxqj-rqcc-2cmp CVE-2026-69153 sev=MODERATE published=2026-08-03T17:11:39Z withdrawn=no — "PostCSS: incomplete fix of GHSA-6g55-p6wh-862q — attacker-controlled sourceMappingURL reads arbitrary .map files when `from` is unset" — events(postcss): introduced=0 fixed=8.5.23
- GHSA-r28c-9q8g-f849 CVE-2026-73646 sev=HIGH published=2026-07-24T16:24:55Z withdrawn=no — "PostCSS: Path Traversal in Previous Source Map Auto-Loading (sourceMappingURL) leads to Arbitrary .map File Disclosure" — events(postcss): introduced=0 fixed=8.5.18
- latest eligible stable: 8.5.28 (2026-09-03T15:13:59.819Z); OSV at that version: []
- parent ranges → max eligible inside each: shadcn@4.11.0 "^8.5.6" → 8.5.28 OSV []; vite@8.0.16 "^8.5.15" → 8.5.28 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> postcss@8.5.15 via "^8.5.6" | vite@8.0.16[direct devDependencies ^8.0.16] -> postcss@8.5.15 via "^8.5.15"

#### qs@6.15.2  (release 2026-05-16T23:19:19.539Z, age 2901.7h)
- GHSA-4mjr-xmp4-gh2g CVE-2026-82417 sev=MODERATE published=2026-09-02T14:45:13Z withdrawn=no — "qs: Denial of Service via Attacker Controlled isBuffer" — events(qs): introduced=2.2.5 fixed=6.16.0
- GHSA-x5fp-wj9c-mxmx CVE-2026-82562 sev=MODERATE published=2026-09-02T14:46:57Z withdrawn=no — "qs array-limit bypass via bracket-key comma parsing" — events(qs): introduced=6.14.2 fixed=6.16.0
- latest eligible stable: 6.16.0 (2026-08-29T23:50:15.803Z); OSV at that version: []
- parent ranges → max eligible inside each: body-parser@2.2.2 "^6.14.1" → 6.16.0 OSV []; express@5.2.1 "^6.14.0" → 6.16.0 OSV []
- chains to importer: shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> express@5.2.1 via "^5.2.1" -> body-parser@2.2.2 via "^2.2.1" -> qs@6.15.2 via "^6.14.1" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> express-rate-limit@8.5.2 via "^8.2.1" -> express@5.2.1 via ">= 4.11" -> body-parser@2.2.2 via "^2.2.1" -> qs@6.15.2 via "^6.14.1" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> express@5.2.1 via "^5.2.1" -> qs@6.15.2 via "^6.14.0" | shadcn@4.11.0[direct devDependencies ^4.11.0] -> @modelcontextprotocol/sdk@1.29.0 via "^1.26.0" -> express-rate-limit@8.5.2 via "^8.2.1" -> express@5.2.1 via ">= 4.11" -> qs@6.15.2 via "^6.14.0"

#### smol-toml@1.6.1  (release 2026-03-23T15:48:57.449Z, age 4205.2h)
- GHSA-7w5x-hrqm-74c2 CVE-2026-85730 sev=HIGH published=2026-09-09T18:07:11Z withdrawn=no — "smol-toml: Denial of Service via malformed TOML documents" — events(smol-toml): introduced=0 fixed=1.7.1
- latest eligible stable: 1.8.0 (2026-08-11T19:09:15.153Z); OSV at that version: []
- parent ranges → max eligible inside each: knip@6.17.1 "^1.6.1" → 1.8.0 OSV []
- chains to importer: knip@6.17.1[direct devDependencies ^6.17.1] -> smol-toml@1.6.1 via "^1.6.1"

#### vitest@4.1.9  (release 2026-06-15T07:23:00.326Z, age 2197.6h)
- GHSA-82fw-gwwq-j7x9 CVE-2026-84373 sev=MODERATE published=2026-09-08T20:46:45Z withdrawn=no — "Vitest: Path Traversal / Arbitrary File Read via @vitest/mocker Redirect Mock" — events(vitest): introduced=2.1.0 fixed=4.1.11 introduced=5.0.0-beta.1 fixed=5.0.0-rc.2
- latest eligible stable: 5.0.0 (2026-09-03T12:24:30.312Z); OSV at that version: []
- parent ranges → max eligible inside each: direct ^4.1.9 → 4.1.11 OSV []
- chains to importer: vitest@4.1.9[direct devDependencies ^4.1.9]
