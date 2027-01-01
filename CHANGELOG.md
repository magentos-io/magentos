# [3.2.0](https://github.com/magentos-io/magentos/compare/v3.1.0...v3.2.0) (2027-01-01)


### Bug Fixes

* **mcp:** enable browser sign-in only when fully configured ([69d9d3b](https://github.com/magentos-io/magentos/commit/69d9d3b5e152c2041b4d1cae1b60f2172048b1b8))


### Features

* **identity:** keep agent owners and add the act claim ([fe80e03](https://github.com/magentos-io/magentos/commit/fe80e03c32cc5085e04ad8c939958e9c0bfcd9d3))
* **identity:** limit connected clients to the mcp tools and let people end their sessions ([28af3d2](https://github.com/magentos-io/magentos/commit/28af3d2454767ddf12bbb5545e63bf156440710e))
* **identity:** sign connected clients in through the browser ([6b20caa](https://github.com/magentos-io/magentos/commit/6b20caa4252b26781144be9b85635ed855a59cc5))
* **infra:** serve mcp sign-in discovery and configure the mcp server ([2d8e7bc](https://github.com/magentos-io/magentos/commit/2d8e7bcc7431b3c50b61171e31369ffa70157198))
* **mcp:** let clients sign in through the browser ([d4bcc0c](https://github.com/magentos-io/magentos/commit/d4bcc0cb2ac3ef54bb38d3d55af8d4c4799dc6ea))
* **web:** list and end connected apps on the account page ([b0e4ea8](https://github.com/magentos-io/magentos/commit/b0e4ea85f2ba5dd90aa99384b916cfa982ba0665))

# [3.1.0](https://github.com/magentos-io/magentos/compare/v3.0.0...v3.1.0) (2026-12-30)


### Bug Fixes

* **analytics:** satisfy clippy and seed a guardrail judgement for the metrics test ([5106760](https://github.com/magentos-io/magentos/commit/5106760cee8f2017c67592ee87b7dfe4ab599f2e))
* **api:** authorize environment change decisions, close the legacy secrets bypass, renumber ADRs ([4e8ef21](https://github.com/magentos-io/magentos/commit/4e8ef21457b09a90bffcb3ace4f93d54fb50fc27))
* **api:** authorize the attempt that is streamed or listed ([b738bcf](https://github.com/magentos-io/magentos/commit/b738bcfc3eef980ebe097633fa6fcb2e28e6d652))
* **api:** check project access before accepting a ticket proposal ([747e461](https://github.com/magentos-io/magentos/commit/747e4619de57fa189c31325640a541ffe8ab8c8e))
* **api:** install a blueprint under the name consumers read ([4bb49ed](https://github.com/magentos-io/magentos/commit/4bb49ed1cdda21cc836c741cbc4d697897927b65))
* **api:** keep naming remotes and importing skills with the deployment ([9c28097](https://github.com/magentos-io/magentos/commit/9c280975c5f0923ad7d0cc693c43df20c872cf15))
* **api:** let agents report verification again after the merge dropped it ([fdbda5e](https://github.com/magentos-io/magentos/commit/fdbda5e3252cf7e884edd6f388334cdf1f335280))
* **api:** list needs-split as agent-only, answer a duty refusal with 409, and update the owner's offered permissions ([1f56b36](https://github.com/magentos-io/magentos/commit/1f56b364e8ff81abf597b207225c6026d2fd78ce))
* **api:** offer only what routes allow and settle every route's rule ([918f514](https://github.com/magentos-io/magentos/commit/918f514805ab75c36d2c5b670a5435a60e06d36a))
* **api:** renumber role migrations after main and cover its new routes ([220d33c](https://github.com/magentos-io/magentos/commit/220d33cd4bdcc2638e0ba92d47c96fa6349dbcba))
* **domain:** drop redundant drop of the lint closure ([32662e8](https://github.com/magentos-io/magentos/commit/32662e8e21a2777d55fa8af587ebffe93f227bac))
* **domain:** let a scope's limits inherit what they do not mention; commit the generated web types ([6b2849a](https://github.com/magentos-io/magentos/commit/6b2849ae34e24a0bd70b82bef3d4a29b81ee284d))
* **domain:** read a selection that only forbids, and commit the generated types ([ee62674](https://github.com/magentos-io/magentos/commit/ee62674f0a6c0c35095a88db477ee0c325f2db2e))
* **domain:** type the scope of a document layer so the tenant is not missed ([7559a9d](https://github.com/magentos-io/magentos/commit/7559a9da5c7150a339b19bc833f25a2e50e2f713))
* **identity:** keep the session prefix on refresh and tolerate replays for 10s ([d365695](https://github.com/magentos-io/magentos/commit/d36569538c623bfcd83fbd8d2e04d664972c229f))
* keep a parent open while its split waits, keep the tool list in budget, seed flow events; commit generated types and golden SQL ([001d78d](https://github.com/magentos-io/magentos/commit/001d78de592d8c45dfb96f6225f42c3bc7bc19bc))
* **mcp): fit the tool list budget with capability_request; fix(runner:** collapse an if ([5aefb7f](https://github.com/magentos-io/magentos/commit/5aefb7f70251bdec66f3346099e31a24b4b1a42c))
* **runner:** close a reviewer's input when its turn ends so the verdict is reported ([6487e2a](https://github.com/magentos-io/magentos/commit/6487e2a98412db8fcb9f47b2be75da3d43ab47f7))
* **runner:** do not let Docker create the workspace volume's workdir as root ([5d283ee](https://github.com/magentos-io/magentos/commit/5d283eee867d3eada8b9b21e724f030c2b89b6c2))
* **runner:** report the push phase only when there is a commit to push ([d2588e6](https://github.com/magentos-io/magentos/commit/d2588e647b1e8867ab3741445e89fca4a248e66d))
* **runner:** run reviews in the task container; let the harness run any command in its container ([38e3ed1](https://github.com/magentos-io/magentos/commit/38e3ed1570c5661b92b5bd254eaee3ef94181b25))
* **runner:** run the checks the repository's files suggest when none are configured ([06c0543](https://github.com/magentos-io/magentos/commit/06c054356acd6f438bffb2cf5dd2680fc6df4c69))
* **runner:** start docker from a host directory when the clone is in the container ([a4f6b59](https://github.com/magentos-io/magentos/commit/a4f6b596823f508eda391569bc75aa12b50c6051))
* **storage:** give the instructions migration its own number ([a4900cc](https://github.com/magentos-io/magentos/commit/a4900cc47f0d38964f9ea88e2dea0c1ead356cdf))
* **storage:** pass a secret's key as one value, and fix a web fixture ([9d268ef](https://github.com/magentos-io/magentos/commit/9d268ef7a802f295765d2d6534db752a11b057ef))
* **storage:** read and write the tenant id of kit images and flow runs ([bb10ff6](https://github.com/magentos-io/magentos/commit/bb10ff67eac61e452f862a45afaaa242fbd4a0d2))
* **storage:** restore migration 0044 as applied and relax the kit settings scope check in 0046 ([cd91473](https://github.com/magentos-io/magentos/commit/cd91473fe39ad069458ad2534cb89b9544093357))
* **storage:** treat an unregistered agent as having the default duty; test the governance page ([4afc797](https://github.com/magentos-io/magentos/commit/4afc797037abd337fac5095b00fc0c122590974c))
* **storage:** write the control event as an object and test loops against postgres ([4bf7079](https://github.com/magentos-io/magentos/commit/4bf7079bd639ec57ec17a9c86a193f99d2594d1a))
* **web:** align page margins, title roles page, add link button ([7600013](https://github.com/magentos-io/magentos/commit/7600013fbfdd713a1aa435860da288a38f963007))
* **web:** build the demo console without type checking and with dev dependencies ([8108045](https://github.com/magentos-io/magentos/commit/8108045d661b77caa659f13034d03a4357f29591))
* **web:** commit the generated guardrail types, and keep the lint and hub test green ([860f7b4](https://github.com/magentos-io/magentos/commit/860f7b4b2eba480785cc8c903bbfe29eb3c182ed))
* **web:** format the skills page, label its scan section, and list it in the hub test ([6a4673b](https://github.com/magentos-io/magentos/commit/6a4673befee038973811659f4754cc48a8d1bc84))
* **web:** give the lint suppression its reason ([2d07436](https://github.com/magentos-io/magentos/commit/2d0743622ba481add3cf7cba0867c974c4ab9ac5))
* **web:** make Connect GitHub work inside forms and reopen the panel ([876e2f2](https://github.com/magentos-io/magentos/commit/876e2f2f4b24389925076f33bc2ffb96504e6e50))
* **web:** make the demo's capacity and agents screens work and animate the landing ([c630848](https://github.com/magentos-io/magentos/commit/c630848c4ef1cf7961ebe996dfb190739767fa81))
* **web:** read an attempt's output and loop from one stream ([7dd347f](https://github.com/magentos-io/magentos/commit/7dd347f28ee0227a2b21365e767deffa7ee2dbfe))
* **web:** scroll the sidebar and main column inside a fixed frame ([0b55218](https://github.com/magentos-io/magentos/commit/0b55218290186c0c17487877de8ed612cd137fb9))
* **web:** serve the demo's static export as is on Vercel ([3653057](https://github.com/magentos-io/magentos/commit/36530576f67907167c81e956f597e2d5428c9d7c))
* **web:** type and format the governance page, and give the demo agents a duty ([c518ee9](https://github.com/magentos-io/magentos/commit/c518ee9dd6ef8a232bcb4fb3228d45ef460a09fa))


### Features

* **access:** declare capabilities in a registry and decide grants and requests in the domain ([8ad65b8](https://github.com/magentos-io/magentos/commit/8ad65b8917f1a1389df36e601428aa87de65f7bf))
* adds rule into gitignore ([45799cb](https://github.com/magentos-io/magentos/commit/45799cb3e8d18400270903ac7e0c644dc90bcf06))
* **analytics:** add live view of attempts, queue and slots ([ccd0b69](https://github.com/magentos-io/magentos/commit/ccd0b690246cd88bb8932460ff9b0ef50941abe6))
* **analytics:** count refused splits ([bebffc5](https://github.com/magentos-io/magentos/commit/bebffc5d9349ced1f56d31eab825fc30235d4eaa))
* **analytics:** learn what guardrails decide, node by node ([923dcc3](https://github.com/magentos-io/magentos/commit/923dcc325d2262cb18883d0a80bebdac3b3925ac))
* **analytics:** measure tests and reviews of changes ([d9683b3](https://github.com/magentos-io/magentos/commit/d9683b32103b88cfd1ab0196677a212123573fda))
* **analytics:** rank loops by their attempts' outcomes ([59fcf4d](https://github.com/magentos-io/magentos/commit/59fcf4da4336c76ec78321982866f0bbe5b79850))
* **analytics:** record flow runs and measure how they go ([e135af2](https://github.com/magentos-io/magentos/commit/e135af23b39c9a17fe98fa8ea65f97dbb9a41db1))
* **analytics:** relate delivered skills to how attempts ended ([ff757f6](https://github.com/magentos-io/magentos/commit/ff757f67fd327bc46ff9b9952c5b452714036d9c))
* **api:** add access routes for grants, requests, and delegation ([39d390a](https://github.com/magentos-io/magentos/commit/39d390ae1f8a3ce2aa53d9c428a027210d417829))
* **api:** add environments, variables, and a task environment route ([1fa13a8](https://github.com/magentos-io/magentos/commit/1fa13a854c8a9d51bb4f11bf91a4bdffb52716c9))
* **api:** add feature briefs, the autonomy rule, and materializing a brief into tasks ([0bbc4e6](https://github.com/magentos-io/magentos/commit/0bbc4e66e0a113f490a68c3b2922867af8b74df9))
* **api:** add role bindings, custom roles and private agents ([a564a84](https://github.com/magentos-io/magentos/commit/a564a849effab5be1c8cd621859c82695a138dad))
* **api:** add tenants, and give new organizations and users the default one ([3476870](https://github.com/magentos-io/magentos/commit/34768704cd19ac19bd977c84115d21563dd8ebfd))
* **api:** add the attempt control route and client call ([ce869c3](https://github.com/magentos-io/magentos/commit/ce869c39826cffe435d09ab269ce35395b79e18f))
* **api:** add verification settings routes ([9aea270](https://github.com/magentos-io/magentos/commit/9aea270a401da76ff6c9374d65d6f8ca8d22d07a))
* **api:** check permissions on the resource a route names ([10cda74](https://github.com/magentos-io/magentos/commit/10cda7422b81f354851415ea37bdf5b82425828b))
* **api:** choose the loop of an attempt with analytics at the claim ([c632aa1](https://github.com/magentos-io/magentos/commit/c632aa10e2f1666b565b7338c7d2b902a3e824e8))
* **api:** deliver a task's parcel in one call with secrets sealed to the runner ([7c73b5f](https://github.com/magentos-io/magentos/commit/7c73b5fcc4098e0c41057346c53c01a1795357f9))
* **api:** discuss a request with the agent before creating a ticket ([ab7bfff](https://github.com/magentos-io/magentos/commit/ab7bfffdd7e3eadaa033edb56b40725c4bcbd63b))
* **api:** keep a person's preferences as a document at the user scope ([570ffdb](https://github.com/magentos-io/magentos/commit/570ffdb0f7edc16c29466a6132139cd162695c5b))
* **api:** let a person answer a split an agent proposed ([fe78ed5](https://github.com/magentos-io/magentos/commit/fe78ed5cc4c8503eedffd88518f5eb9e1119e4bc))
* **api:** let a repository choose its agents' environment ([d136fe5](https://github.com/magentos-io/magentos/commit/d136fe5b4974f7e6dcaedddd1be1e5770c44f906))
* **api:** let a task name the environment it runs with ([abb4bc7](https://github.com/magentos-io/magentos/commit/abb4bc77732d029d05aaf3bb7086c008263a7e2d))
* **api:** let agents propose environment changes for a person to approve ([3ef9288](https://github.com/magentos-io/magentos/commit/3ef9288c249f4ad8edb286d167feed7b7e21a963))
* **api:** let agents report tests and reviews, and send failed verification back ([76d65aa](https://github.com/magentos-io/magentos/commit/76d65aa34e273b45c112533ce1646831ff7e801f))
* **api:** manage, approve, assign, import and deliver skills ([85554bc](https://github.com/magentos-io/magentos/commit/85554bcf716f48926d11924b76b156e03ced44d9))
* **api:** read a change's tests, reviews, and verification state ([7288b77](https://github.com/magentos-io/magentos/commit/7288b7713d8522ec4b3e6972cfd6562e1fae787c))
* **api:** set, validate, simulate and enforce guardrails ([f4f5439](https://github.com/magentos-io/magentos/commit/f4f5439f11586b87829072ff1a6de807541321b3))
* **api:** split tasks into subtasks within runtime-editable limits ([afb4818](https://github.com/magentos-io/magentos/commit/afb48182148ccc89c9f97fa3ce86287b3736555d))
* **auth:** add the environment.manage capability for environments and variables ([67e2219](https://github.com/magentos-io/magentos/commit/67e2219c14cb4ed11277bcf4bb1b14e01619b204))
* **catalog:** load language packs, presets, and tools from documents ([850a602](https://github.com/magentos-io/magentos/commit/850a602eb366eea1477042aba090023578c02640))
* **cli:** add access commands, ops entries, and client calls ([eaad0d4](https://github.com/magentos-io/magentos/commit/eaad0d40a0f11f6189e2831479679d37f73809e3))
* **cli:** add kits commands, kit settings operation, and client calls ([d1dd056](https://github.com/magentos-io/magentos/commit/d1dd0564e2ee6277726e8571b0ae030824760fc0))
* **cli:** control an attempt from the operations catalog and the cli ([e8ca46b](https://github.com/magentos-io/magentos/commit/e8ca46b17ea54748f414062cefb5075cf8d750da))
* **client:** add typed calls for documents, blueprints, flows and features ([06f0325](https://github.com/magentos-io/magentos/commit/06f0325b29f31b0077caf7f01d34fb050ed195f8))
* **cli:** manage environments and variables from the client, ops, and CLI ([38de682](https://github.com/magentos-io/magentos/commit/38de682043d566958ad17de643d97efb0351e760))
* **contracts:** add guardrail documents, evaluation and versioned storage ([028e369](https://github.com/magentos-io/magentos/commit/028e369fc850ee6f34c8a65c69405625c925e5d9))
* **contracts:** add skills with drafts, approval, assignment and resolution ([2a22521](https://github.com/magentos-io/magentos/commit/2a225218e0ff7e7490eaaea2269118ef99517569))
* **contracts:** add subtasks with a parent task, rollup, and new read-only task kinds ([d968958](https://github.com/magentos-io/magentos/commit/d9689584349485e6c7432d7765629de28bdc6c86))
* **contracts:** add the loop document kind ([cd212a8](https://github.com/magentos-io/magentos/commit/cd212a897de605ec440fbde0c1da14b063f99763))
* **crypto:** add the shared crypto component with envelopes and manifests ([4a163ba](https://github.com/magentos-io/magentos/commit/4a163bad933a76587ed9147d5ac7d81fccb420d3))
* **demo:** add a second project so scoped addresses have something to switch ([01a08eb](https://github.com/magentos-io/magentos/commit/01a08eb9ae08b5e782d2b458c47b12f476ebbb3a))
* **demo:** present the adaptive console and the silent worker on the site ([46b469b](https://github.com/magentos-io/magentos/commit/46b469bec18c2fd32bb61c9ee53993974c524643))
* **demo:** script a silent worker, a lost lease, refused checks and a failure ([c4d0084](https://github.com/magentos-io/magentos/commit/c4d00848b717d3cc1b7bad768721f87cbb6ca093))
* **demo:** use scoped addresses in the demo and tour the new tabs ([b660334](https://github.com/magentos-io/magentos/commit/b66033413e2aa446161dd7e95d66182d531d7a60))
* **demo:** walk the tour step by step through the new console ([2e20d57](https://github.com/magentos-io/magentos/commit/2e20d572d5ce6ee3f6cd7d887d31732b8233bb95))
* **domain:** add loops, their rules, and the standard loop ([b35dea7](https://github.com/magentos-io/magentos/commit/b35dea79dd5b89de370281f293e5659cc8ee0251))
* **domain:** add verification rules, glossary terms, and ADR 0009 ([43efbf8](https://github.com/magentos-io/magentos/commit/43efbf87a8600e6836e82e10fefab3b59030ef35))
* **domain:** let a failing attempt gate a module ([b8a4318](https://github.com/magentos-io/magentos/commit/b8a431878cd1ba9c141fc3f09b711c289e88036b))
* **domain:** let matching and placement decide who tests and reviews ([428fae2](https://github.com/magentos-io/magentos/commit/428fae26175984f8c4c13efa0be98d421298f0df))
* **domain:** resolve environment layers and agent access ([fde915b](https://github.com/magentos-io/magentos/commit/fde915b822b0351a379178a8784ed31e5189048f))
* **domain:** resolve what a run may be and do from every scope, narrowing only ([b1a6a6f](https://github.com/magentos-io/magentos/commit/b1a6a6f9b39ee6265e1f46e7d4d21f687ed5be76))
* **domain:** select the loop of a task by policy and rules ([90e0a98](https://github.com/magentos-io/magentos/commit/90e0a980504d4eee9c9d7007d8fb11969b3eec4c))
* **guardrails:** require approvals from humans and agents separately ([50a277a](https://github.com/magentos-io/magentos/commit/50a277af6b8470ecdc3d2e66f381f341ffba286e))
* **infra:** add a Helm chart for Kubernetes ([2802723](https://github.com/magentos-io/magentos/commit/2802723bf11beeea7a7daff5afd5d50f872068e4))
* **infra:** add a production Compose deployment ([a46c48a](https://github.com/magentos-io/magentos/commit/a46c48aece2af340badd47725cc7966b31b25054))
* **infra:** add a Terraform deployment for AWS behind an ALB ([3944ed7](https://github.com/magentos-io/magentos/commit/3944ed7a05c85e9e582eeb84739b78f2890ccb9a))
* **infra:** add an on-premises deployment with HTTPS on a LAN host ([dbe1e4f](https://github.com/magentos-io/magentos/commit/dbe1e4fdd889924b3a78cce2534a406717ec208b))
* **instructions:** add scoped instruction blocks delivered to the lease holder ([6bbd5df](https://github.com/magentos-io/magentos/commit/6bbd5df15cafcec762194575ab34096d90fa46b4))
* **kits:** detect every pack of a repository and answer each beside the main one ([d49309d](https://github.com/magentos-io/magentos/commit/d49309d1ea3ea504f48850b41f2e5184d9cfc350))
* **kits:** keep each scope's kit settings and serve the catalog and run profile ([299086a](https://github.com/magentos-io/magentos/commit/299086af0259cfff1124499ce1bfc6dd5c1375a8))
* **kits:** render kit images, build them on an agent that may, and accept only a matching build ([f9e0bb7](https://github.com/magentos-io/magentos/commit/f9e0bb74703aac29f2f386f39834f271a6166a5c))
* **mcp:** let an agent ask a person for a capability it lacks ([54f870f](https://github.com/magentos-io/magentos/commit/54f870fbf17a1a9dde8457b752dc6f5c6184cdd6))
* **mcp:** let an agent split a task or read its limits ([dde0bdb](https://github.com/magentos-io/magentos/commit/dde0bdb81f93637edeef0295d4ed912dd47c55a5))
* **ops:** add operations for documents, flows, splits and features ([c59e00e](https://github.com/magentos-io/magentos/commit/c59e00eec1dc4471671b8e9fd9e648020f1cce50))
* **runner:** certify the attempt key with the host's identity before secrets are sealed ([332ac62](https://github.com/magentos-io/magentos/commit/332ac6241591561d11f81be0a22d457547616f08))
* **runner:** choose the docker image by the detected pack ([4c32b78](https://github.com/magentos-io/magentos/commit/4c32b7843e9765fcddb06642bcbe87c3a78551cc))
* **runner:** clone each docker task inside its container ([745ce07](https://github.com/magentos-io/magentos/commit/745ce071f04e3c2d99f1e14ed6c36786948a32da))
* **runner:** deliver the task's variables and environment to checks and harness ([6899e24](https://github.com/magentos-io/magentos/commit/6899e24dbcc8c603e27faba84ae4650d2e12327e))
* **runner:** name the host config exactly and set the cache directory ([bb1d13b](https://github.com/magentos-io/magentos/commit/bb1d13b99758755c467fe456d6b6c6449b32856a))
* **runner:** pass chosen host variables into docker task containers ([798675c](https://github.com/magentos-io/magentos/commit/798675ccffef4b7db312a19ffc21ccb5eb7731eb))
* **runner:** pause, gate, and edit an attempt at module boundaries ([1365dcd](https://github.com/magentos-io/magentos/commit/1365dcd5e7c1da6ea744052037d2addee83de4b2))
* **runner:** refuse to push a change that contains a delivered secret value ([01c668f](https://github.com/magentos-io/magentos/commit/01c668f2110668f680c2423c45aebcb35495b4b5))
* **runner:** report the steps of the loop as typed output lines ([e7e9e44](https://github.com/magentos-io/magentos/commit/e7e9e44f6884aa74ac286b98f3db21c1add4836d))
* **runner:** run a task under its kit: gated commands, closed container, egress proxy, tool cache ([def9e40](https://github.com/magentos-io/magentos/commit/def9e40b841279b22c4a01bfc1d8177c01e829f3))
* **runner:** run each detected pack's checks in a container of its own image ([e4df46b](https://github.com/magentos-io/magentos/commit/e4df46bd4970b43a0e02c33287edbc7e41f928d6))
* **runner:** share kit profiles and image pulls between sessions ([04fbd75](https://github.com/magentos-io/magentos/commit/04fbd7573294f929553e61d6eeaaf8beff35b836))
* **runner:** test and review changes as agents, reporting each check ([151d7d7](https://github.com/magentos-io/magentos/commit/151d7d789dc851ee82d19a9a4e40905ac91c2d80))
* **runner:** work planning tasks and ask for a split when a change is too big; add the governance console page ([87134a9](https://github.com/magentos-io/magentos/commit/87134a982255454019129f44b8ee16c926ccc9e7))
* **secrets:** add the repository scope and environments to secrets ([ce7040a](https://github.com/magentos-io/magentos/commit/ce7040a8507f9ffe7d580adb0734c9cb61646274))
* **storage:** add agent duties and the runtime-editable duty matrix ([fbf419f](https://github.com/magentos-io/magentos/commit/fbf419f6a42fc61a74fe1eb96f611ddf74e5c2aa))
* **storage:** add environments, variables, and environment-scoped secrets ([092ab62](https://github.com/magentos-io/magentos/commit/092ab62d2ae5791be5c9aa8990e0e9f097abd2be))
* **storage:** add flows, their runs, and the blueprint catalog ([3b1fa34](https://github.com/magentos-io/magentos/commit/3b1fa34669cd7f80e19430a2954c60f2ebcaffcb))
* **storage:** add tenants and resolve every scope chain in one place ([7dd65c7](https://github.com/magentos-io/magentos/commit/7dd65c721c7790ee31883e0ae44146e110a9802d))
* **storage:** add verification settings per scope and tables for tests and agent reviews ([c02439e](https://github.com/magentos-io/magentos/commit/c02439e5f2e84ae99059794f86171fe0d67349f6))
* **storage:** add versioned documents with history, rollback, approval, and proposals ([4800e50](https://github.com/magentos-io/magentos/commit/4800e50616025e8fd7b4ac00332246c24eb59484))
* **storage:** control an attempt in flight ([ef2ca1e](https://github.com/magentos-io/magentos/commit/ef2ca1e0fd1f03c890d0007d070ce2dbdf40029f))
* **storage:** judge tests and agent reviews when deciding a merge ([d96c4d2](https://github.com/magentos-io/magentos/commit/d96c4d26c7fbf1df11b6b47b84f4cc048ba2128e))
* **storage:** keep a revision history of environments with rollback ([3f6d177](https://github.com/magentos-io/magentos/commit/3f6d1772fbbed73efdde4b0c6e85ed55098783ef))
* **storage:** keep access grants, agent requests, and the delegation setting ([62353b4](https://github.com/magentos-io/magentos/commit/62353b4b4a4c1f9beb4b9b35ad07f9c96fdd2066))
* **storage:** pick the loop with the selection and say why ([0c1d09c](https://github.com/magentos-io/magentos/commit/0c1d09ce47fa43d815101a3e295eb5ec3601f1e0))
* **storage:** pin the loop an attempt runs at the claim ([269a7f6](https://github.com/magentos-io/magentos/commit/269a7f6599e70198692a701aeb32e61fc10b087a))
* **storage:** record a refused split as an event ([9fdb4df](https://github.com/magentos-io/magentos/commit/9fdb4df4bb2427dbe144498537b24c583390797c))
* **storage:** spawn tests and reviews on proposal and match them by role ([d83b9dc](https://github.com/magentos-io/magentos/commit/d83b9dca9b0586cbf2b409fbc0c9fabc6304597d))
* **sync:** mirror environments to and from GitHub with one source per link ([8081565](https://github.com/magentos-io/magentos/commit/8081565395443cbac4a041d733a8fa762c5d3ed1))
* **tui:** show a task's flow and approve its next step ([c264a0a](https://github.com/magentos-io/magentos/commit/c264a0a3f8bc56250ab7e6b5d6c97546a9b71bee))
* **tui:** show the documents a scope holds ([b7eb9e6](https://github.com/magentos-io/magentos/commit/b7eb9e65d2e1f64fb842b333a1f3db3ae3f101cc))
* **tui:** show the limits in force at the repository in scope ([db84fc2](https://github.com/magentos-io/magentos/commit/db84fc2d838ba58a2e5b0b37e47db79efea5ee1d))
* updates demo website ([4d338cb](https://github.com/magentos-io/magentos/commit/4d338cb9ef5e40ecbb082544da87388e1340cedc))
* **web:** add a demo site with the console on fake data ([69d31af](https://github.com/magentos-io/magentos/commit/69d31afc91da980758916420dec305785787c022))
* **web:** add analytics to the demo on fake data ([ea979ca](https://github.com/magentos-io/magentos/commit/ea979ca24cd9e21f7142774c085f547f6ac2dfbd))
* **web:** add more skills and guardrails to the demo ([1bcd938](https://github.com/magentos-io/magentos/commit/1bcd9388869c251f42b29efd7ab3b2cf43e33b9d))
* **web:** add the guardrails centre with a tree and text editor ([d17c344](https://github.com/magentos-io/magentos/commit/d17c3449b8a2a9c24a0836d14c702c170ac20d1c))
* **web:** add the inventory to the demo site on fake data ([d9deb04](https://github.com/magentos-io/magentos/commit/d9deb046b128f4b1cc282ff928306c1d2ba50b53))
* **web:** add the inventory with skills and guardrails, and an assignment tree ([97550a0](https://github.com/magentos-io/magentos/commit/97550a04f013175fd5e8f61a6f4a36e1463631ab))
* **web:** add the Kits and access section: packs, settings, images, grants, and requests ([d627b4f](https://github.com/magentos-io/magentos/commit/d627b4f36b507eb87017d29cf96c35800d9d8bd1))
* **web:** add the kits page to the project settings tabs; regenerate the operations ([b8e0a24](https://github.com/magentos-io/magentos/commit/b8e0a241f8b8c3e9a0397c62b82addab87e69094))
* **web:** add the skills centre ([1018c84](https://github.com/magentos-io/magentos/commit/1018c8456ae1b4023bc82820bdf5ba745e433e79))
* **web:** add the workspace map, a pure model of pages, scope and paths ([e3e588c](https://github.com/magentos-io/magentos/commit/e3e588c2746faaf4c1dbd01eec267be803e8803a))
* **web:** add wizards to create and import skills and guardrails ([5a3f33d](https://github.com/magentos-io/magentos/commit/5a3f33dc8d8856d0f0014fd18c42b5b5c798a991))
* **web:** answer what needs you from any page, with a tab count and notifications ([7934e68](https://github.com/magentos-io/magentos/commit/7934e687c2c460c04d97de553dd36475a4f832d8))
* **web:** edit a flow as a form ([7be1a29](https://github.com/magentos-io/magentos/commit/7be1a29fd3b1e3a23a99f07c05d9068fda86a05e))
* **web:** edit environments, variables, and a repository's agent environment ([1242c4d](https://github.com/magentos-io/magentos/commit/1242c4d84ff776c0d0a8f2a6dfd13a0c73b46303))
* **web:** edit loops as a form and preview which loop a task gets ([e1a96d7](https://github.com/magentos-io/magentos/commit/e1a96d7e5a73e590227ad124b3eaf4dfa6c28e3e))
* **web:** history, proposals, sync links, and host trust screens ([e9bf8a4](https://github.com/magentos-io/magentos/commit/e9bf8a4bb32a556d59c8f905f039ed59df6c058b))
* **web:** keep an allow-listed query cache per user across reloads ([a870954](https://github.com/magentos-io/magentos/commit/a87095477a261cf5441afaaad67e0fe71bbb0cac))
* **web:** let a person save their own preferences ([f855876](https://github.com/magentos-io/magentos/commit/f8558767bfcd53e77e76ce04fc01799ba853fba8))
* **web:** let features offer widgets to other pages' slots ([e28e71d](https://github.com/magentos-io/magentos/commit/e28e71d3968cadc90ea2634c58413f0b83cd7dad))
* **web:** opt agents in to tests and reviews, and say what the approvals mean ([11a900d](https://github.com/magentos-io/magentos/commit/11a900dbf2ab6c6860c151c948226bef74fea67b))
* **web:** pin, hide and reorder navigation, with a phone bottom bar ([6ae4fa6](https://github.com/magentos-io/magentos/commit/6ae4fa6c1e37103e6fe57ab4b3e266113d7accf4))
* **web:** rebuild the console around the atelier design ([d8dd170](https://github.com/magentos-io/magentos/commit/d8dd17060f6b464a5b6aa96e74c9228ee6d52789))
* **web:** redesign the console around organizations, projects, and setup ([5c73a2b](https://github.com/magentos-io/magentos/commit/5c73a2b89f5fa133f3662d252d8eb2a14ec4bdcf))
* **web:** redraw the assignment tree with switches and clear reach ([bc52cbe](https://github.com/magentos-io/magentos/commit/bc52cbe5ed9d8a4aeac489f7de7c6ec9a7d05337))
* **web:** rethink the inventory as one workspace per kind ([33a1e7b](https://github.com/magentos-io/magentos/commit/33a1e7bd0f48692a24269c5f7c1ed04753c69146))
* **web:** show an attempt's loop as a timeline with controls ([a333316](https://github.com/magentos-io/magentos/commit/a33331697ae5924321d5a064f2f4520d3db76f31))
* **web:** show analytics on the inventory for skills and guardrails ([c5832a5](https://github.com/magentos-io/magentos/commit/c5832a5fb29e567e39c9d33621b901aedb27a2fc))
* **web:** show and set tests and reviews of changes ([131d643](https://github.com/magentos-io/magentos/commit/131d643b16d62b513283f3b345ff672fe2ba93b7))
* **web:** show scoped, nested addresses through the router's rewrite ([58b903f](https://github.com/magentos-io/magentos/commit/58b903f7ba3ddb0af537b5d9e46ceb2941861c3a))
* **web:** show the code being written and a before/after review in the demo ([e633da6](https://github.com/magentos-io/magentos/commit/e633da6bc37c80d11af89e07f4279bba4bc16626))
* **web:** show the flow step and the proposed split a person decides on ([9b3073a](https://github.com/magentos-io/magentos/commit/9b3073a4340cdea68c97eb709ccd110096726eb6))
* **web:** simplify console journey and navigation ([67a09e5](https://github.com/magentos-io/magentos/commit/67a09e5331d3029f12f3a8afe1e9f2daf7de947d))
* **web:** start a flow on a new task ([07126dc](https://github.com/magentos-io/magentos/commit/07126dca2253f35486c5ba76809737739795efa9))
* **web:** unify buttons, regroup the sidebar, rank task actions ([fedf1da](https://github.com/magentos-io/magentos/commit/fedf1da3ffb6ee3babe0b99e975f61656d5d2856))
* **xtask:** extract the API routes and operations catalog ([18e416b](https://github.com/magentos-io/magentos/commit/18e416bfb6e2ab83f80836eb1581cf81e8b0cb5d))
* **xtask:** extract the crate graph for the architecture explorer ([857b4ab](https://github.com/magentos-io/magentos/commit/857b4abe3db5e5583d41bb505f8037d25dd63065))
* **xtask:** extract the event flow for the architecture explorer ([a520f9c](https://github.com/magentos-io/magentos/commit/a520f9cf3566db20697ed6541e3ce072b83561ca))
* **xtask:** extract the runtime topology from compose.yaml ([c27d1ca](https://github.com/magentos-io/magentos/commit/c27d1cac1c8658630dab53478b45266401fe023b))
* **xtask:** fail check on weakened tests and list paths a human reads ([d1694e5](https://github.com/magentos-io/magentos/commit/d1694e55d7a91ad5e1ea3388ec37d7ff8732175f))
* **xtask:** serve the architecture explorer on demand ([9c4f0b5](https://github.com/magentos-io/magentos/commit/9c4f0b59c3fd8584d0b0076010df44312e7d7b72))


### Performance Improvements

* **build:** keep line tables only in debug builds ([51ccec8](https://github.com/magentos-io/magentos/commit/51ccec84e4900fef68dc1d93b7d0592c79fdb41e))

# [3.0.0](https://github.com/magentos-io/magentos/compare/v2.1.0...v3.0.0) (2026-12-08)


* feat(runner)!: clone repositories on demand through the git proxy ([47fd5e4](https://github.com/magentos-io/magentos/commit/47fd5e4a25959f71e61cc10e0bb3df8cc613ca81))


### Bug Fixes

* **tui:** read attempt activity and regenerate web types ([7fc3c2d](https://github.com/magentos-io/magentos/commit/7fc3c2d005c30f08a8dff1fc919216122096316a))


### Features

* **analytics:** evaluate alert rules and publish events to nats ([17704c4](https://github.com/magentos-io/magentos/commit/17704c400ee4a4b9bc43fed991577d1881bd204c))
* **analytics:** export daily parquet partitions with a manifest ([568689e](https://github.com/magentos-io/magentos/commit/568689ee48d04d3f4c9cd51ead278b7026609376))
* **analytics:** give bi tools row-level secured read access ([f3c539a](https://github.com/magentos-io/magentos/commit/f3c539afedf89ab08fd9af98b6b8bdc84596b665))
* **analytics:** receive otlp metrics as reported points ([6e9f319](https://github.com/magentos-io/magentos/commit/6e9f3199da7a5d95c5be8968b31653a2dd924a04))
* **api:** add versioned placement policies and runner host offers ([79567b4](https://github.com/magentos-io/magentos/commit/79567b435fa38fc841d3eba15846bfa60e206ab1))
* **api:** register runner hosts that share capacity across projects ([5773f34](https://github.com/magentos-io/magentos/commit/5773f349a2dc0def03c3dd51267015531f859fb5))
* **api:** report runner host availability as reported facts ([bdd1696](https://github.com/magentos-io/magentos/commit/bdd1696816bb617a14e7d353f6cb9f9274b368c2))
* **api:** stream attempt output and activity to viewers ([ae6f64a](https://github.com/magentos-io/magentos/commit/ae6f64a72577e22e849ca0494bf12b46f9713021))
* **contracts:** describe alert rules and the events analytics publishes ([264ab5e](https://github.com/magentos-io/magentos/commit/264ab5e98f1f1e071e25aeb38384516bec7241f4))
* **contracts:** describe opentelemetry points agents send ([3dce7cd](https://github.com/magentos-io/magentos/commit/3dce7cd8d28a882bce8accb9912ac066a656a4fc))
* **domain:** match tasks to typed capabilities and host capacity ([c677805](https://github.com/magentos-io/magentos/commit/c677805c152fd3d924274ec7d8c9945321af5ef1))
* **identity:** issue service keys that may only read analytics ([61d04c6](https://github.com/magentos-io/magentos/commit/61d04c6fe12d1e71e06ddaa8df74f47126355711))
* **runner:** default the git identity and delete unused clones ([6f75378](https://github.com/magentos-io/magentos/commit/6f75378fbaa9c1ff3a7e28f6e43b11126173b223))
* **runner:** deliver messages to running attempts ([75d8bb3](https://github.com/magentos-io/magentos/commit/75d8bb36d424a2551257ced11d14b29e2c640e12))
* **runner:** push lost leases, new work, and drains to sessions ([08e7f28](https://github.com/magentos-io/magentos/commit/08e7f28c78d36e68ebe0f8ea2092fc48a0f4f0f4))
* **runner:** report host load and follow re-enrolled tokens ([b6569ce](https://github.com/magentos-io/magentos/commit/b6569cef8d9a03471416b09200616d6a8c3642e6))
* **runner:** report live attempt activity and output ([1daedf6](https://github.com/magentos-io/magentos/commit/1daedf612bb3656b81e12603904e482b8414e48f))
* **runner:** run a repository's tasks without a working copy ([a710ead](https://github.com/magentos-io/magentos/commit/a710ead0f5cb761e0c4fe2bf8d8a3bdc7e05ec6a))
* **runner:** run each task in a docker container limited to its reservation ([d3640ff](https://github.com/magentos-io/magentos/commit/d3640ff4546cd0014b9c09d007bdd4692948adfc))
* **storage:** only offer tasks a runner can clone through the proxy ([e6e2e93](https://github.com/magentos-io/magentos/commit/e6e2e93c208f4675e7d7f500df704ca29d5cc62d))
* **storage:** store what live attempts report ([085efd1](https://github.com/magentos-io/magentos/commit/085efd1fd4dcb94e4a966988eb058c247aa62b47))
* **tui:** show recent metrics and alert rules in an analytics view ([39d12c7](https://github.com/magentos-io/magentos/commit/39d12c70ed1dfd53c5ca43a2e14e65c980d88aba))
* **tui:** watch runners and talk to their attempts ([bf470e1](https://github.com/magentos-io/magentos/commit/bf470e15ec461169b89dc9586722bf904f1d4cd4))
* **web:** show runner hosts, requirements, and reservations ([2ba8477](https://github.com/magentos-io/magentos/commit/2ba847721dbc754e156828ceceec8a15e912c5d8))
* **web:** watch runners and talk to their attempts ([253f9cd](https://github.com/magentos-io/magentos/commit/253f9cdfc4f2a4122c7303f1b42595f0000338ec))
* **worker:** reserve ready tasks for runner slots by least cost ([44a42ee](https://github.com/magentos-io/magentos/commit/44a42ee203585d21d008c78711975a7c37cba3a7))


### BREAKING CHANGES

* move [runner] and [harness] to .magentos/runner.toml; repositories need a connection and the Git proxy.

# [2.1.0](https://github.com/magentos-io/magentos/compare/v2.0.0...v2.1.0) (2026-12-01)


### Features

* **analytics:** accept what runners report about their attempts ([d36db2c](https://github.com/magentos-io/magentos/commit/d36db2c2ac4d29c81c61a9e1bd6bdbd816fc270f))
* **analytics:** add the client other services call analytics with ([25668dd](https://github.com/magentos-io/magentos/commit/25668dd716c7de2f2fa1041ba79f0e2cea0d065c))
* **analytics:** cost model usage with versioned prices ([50c2eba](https://github.com/magentos-io/magentos/commit/50c2ebac3f6e06ebab8c091d09eeba5d1d0cd18f))
* **analytics:** define versioned metrics within a planned budget ([d9a9683](https://github.com/magentos-io/magentos/commit/d9a96835f5855ec9c786391f0a6696f37053477b))
* **analytics:** estimate attempt duration, success, and cost ([7ba1bdb](https://github.com/magentos-io/magentos/commit/7ba1bdb6673d23c0bfbb87a3b6bc5d45a962b69d))
* **analytics:** roll facts up hourly and measure the queue ([6936326](https://github.com/magentos-io/magentos/commit/6936326fac8ec46fa9af21bcc920fa2ba74f075a))
* **api:** forward analytics requests to the analytics service ([4cf4902](https://github.com/magentos-io/magentos/commit/4cf49024119209d4ce868ea3bd31b2f99d3c5ddd))
* **cli:** query analytics metrics from the command line ([02dc044](https://github.com/magentos-io/magentos/commit/02dc044e5a9aa176d31011b5541b21113729ff8e))
* **contracts:** add the gauge metric kind ([7eda33e](https://github.com/magentos-io/magentos/commit/7eda33ef90cbcf6590998905d32780a0383c6aef))
* **contracts:** describe estimates as distributions to sample ([0a180dd](https://github.com/magentos-io/magentos/commit/0a180ddc40cebe38664ccfb6329ef3474a2550c0))
* **contracts:** describe metrics defined through the api ([a689d52](https://github.com/magentos-io/magentos/commit/a689d5215b49a2ddd01560a202325b1b6b332c85))
* **contracts:** describe model prices for analytics ([80047c9](https://github.com/magentos-io/magentos/commit/80047c9fadb552763aeea7a78665f08ad5f5406a))
* **contracts:** describe what runners report to analytics ([49c9907](https://github.com/magentos-io/magentos/commit/49c990783b3669b4e7abc25ee7e8c2414eac3e37))
* **runner:** report phases, checks, and token usage to analytics ([dc92e1b](https://github.com/magentos-io/magentos/commit/dc92e1bd45a006dcc78a5fa1776dfd9a83f46dc6))

# [2.0.0](https://github.com/magentos-io/magentos/compare/v1.18.0...v2.0.0) (2026-12-01)


* feat(api)!: take the acting user from the token, not X-Magentos-User ([7a6ef0c](https://github.com/magentos-io/magentos/commit/7a6ef0c2205d8a48fc12647b5cfc293e4632e8ca))
* feat(api)!: trust only tokens the identity service vouches for ([fbd5056](https://github.com/magentos-io/magentos/commit/fbd50568226b994624839aef870edfde9792fcdb))
* feat(identity)!: make users accounts of the identity service ([d82cde1](https://github.com/magentos-io/magentos/commit/d82cde179aa7b79aeeb51b075201a23fee097c74))


### Bug Fixes

* **api:** hand the identity service's redirects back to the browser ([9e74482](https://github.com/magentos-io/magentos/commit/9e74482b28cef5e49289a7b91b3dfebdc0760151))
* **api:** keep a developer's .env out of the OAuth tests ([9ab68fe](https://github.com/magentos-io/magentos/commit/9ab68fe68aea4f06fad0f56ec0b1a79b99909c01))
* **infra:** let compose start other services without the identity key ([41d38fe](https://github.com/magentos-io/magentos/commit/41d38fe4d6595b442210d5a66a194887008a222a))
* **nginx:** updates resolver configuration and improve proxy settings ([739832f](https://github.com/magentos-io/magentos/commit/739832f2e17460c4c625f3c30c43d25d8edf7e0e))
* **runner:** keep agent tokens away from hooks and redirects ([21a2659](https://github.com/magentos-io/magentos/commit/21a265937f74a22aded06b3bdcc2a3e360628cee))
* **runner:** pass the git proxy credential from sessions ([f998ce9](https://github.com/magentos-io/magentos/commit/f998ce99db2e12880fd9fc3e2115f45ed3dcc558))
* **runner:** skip commit hooks and drop verbatim path prefix on Windows ([10ddf05](https://github.com/magentos-io/magentos/commit/10ddf051c6527f9c2f16851e7b91340dba54dd5d))


### Features

* adds web shell feature with terminal support ([76bbc78](https://github.com/magentos-io/magentos/commit/76bbc78f219e432150b8caba54d44c18f73ba643))
* **analytics:** answer metric queries under row-level security ([c8affd4](https://github.com/magentos-io/magentos/commit/c8affd4fd49b07f6980ee0076844c38bb10f83f1))
* **analytics:** ingest events from the bus and the history ([095f76a](https://github.com/magentos-io/magentos/commit/095f76aaa94312561d8342aa50bb0295440779c9))
* **analytics:** project attempts, changes, and dimensions from events ([3fc6a22](https://github.com/magentos-io/magentos/commit/3fc6a2289c89c870014b982f03f6d9fcf7efd17c))
* **analytics:** start the analytics service with its own database ([63c8f53](https://github.com/magentos-io/magentos/commit/63c8f5391de586278bfd0f23d4f22dacf83b8382))
* **api:** accept the access tokens of signed-in users ([d88953f](https://github.com/magentos-io/magentos/commit/d88953f0e9773d4b8b82ad776769586845ada8d8))
* **api:** add POST /v1/tasks/next for agents ([acaae45](https://github.com/magentos-io/magentos/commit/acaae45646c6995b4d9d7aab2163a0c98fbf4bd7))
* **api:** export the event history in pages ([bf24c8f](https://github.com/magentos-io/magentos/commit/bf24c8f8a163c6929219ac7e0b01a320a463d693))
* **api:** let tasks/next keep to one repository ([2c24d78](https://github.com/magentos-io/magentos/commit/2c24d782abe6ab44369753d8141467c986337137))
* **api:** serve git through a proxy that checks the lease ([5bb2400](https://github.com/magentos-io/magentos/commit/5bb240038699a103c8312627d717a61597a733be))
* **api:** serve scoped secrets to lease holders ([979a412](https://github.com/magentos-io/magentos/commit/979a4123faa27de3cd57a21315136c4200258551))
* **auth-token:** add access token claims, signing, and verification ([cb51fe8](https://github.com/magentos-io/magentos/commit/cb51fe8bd8a962da28e13c4403ae1b90f829e6aa))
* **cli:** add magentos run behind the runner feature ([e13f3c8](https://github.com/magentos-io/magentos/commit/e13f3c814691979c848f4031622682d4d5c83167))
* **cli:** add tasks next and tag agents ([5f03e32](https://github.com/magentos-io/magentos/commit/5f03e3232da0a51037399782d21db63ebb33d2b2))
* **cli:** add the git proxy remote and credential helper ([e849059](https://github.com/magentos-io/magentos/commit/e84905933a746098e9ad443a991bae2b86d5efae))
* **client:** add the next_task call ([6c6be8e](https://github.com/magentos-io/magentos/commit/6c6be8ecf666cb260d0724274af33ec0c3741a5e))
* **client:** name the git proxy remote of a repository ([20a7ca4](https://github.com/magentos-io/magentos/commit/20a7ca4f366c918e81b65bb6d235f259acf7e652))
* **cli:** give each enrolled agent its own credentials file ([87d6614](https://github.com/magentos-io/magentos/commit/87d6614360316b9ad4a0de3c640ba354f147991f))
* **cli:** manage scoped secrets ([0885621](https://github.com/magentos-io/magentos/commit/0885621c073f43ea8362ec0ae6a06ca6e8e2f436))
* **cli:** sign in with magentos login and keep the session ([69b1b39](https://github.com/magentos-io/magentos/commit/69b1b39cea8c3448f171a1a09ef75ae962133132))
* **contracts:** add agent tags and the task_next request and response ([84b0e24](https://github.com/magentos-io/magentos/commit/84b0e2438b15590a8b186ca8999be3e170f3d527))
* **contracts:** add scoped secret types ([c159ba4](https://github.com/magentos-io/magentos/commit/c159ba4e7e11742cb5775b90d799bfe476a1cad4))
* **contracts:** add the CloudEvents envelope of the event bus ([05b9362](https://github.com/magentos-io/magentos/commit/05b9362864fdc79ade58c1512f9f9a09651bc3d9))
* **contracts:** describe analytics queries, metrics, and estimates ([878c4eb](https://github.com/magentos-io/magentos/commit/878c4eb3e7d1f4d985ce2b0497ae3986f816276e))
* **contracts:** name the branch of each task lease ([1e70df3](https://github.com/magentos-io/magentos/commit/1e70df3444f3ed0af8cbe7a82c39824d0109475e))
* **contracts:** parse task branches and refuse another lease's branch ([5a6c30d](https://github.com/magentos-io/magentos/commit/5a6c30da59c41d741bdcd58b197f6a926bd66038))
* **contracts:** type the task lifecycle event payloads ([51f5442](https://github.com/magentos-io/magentos/commit/51f544204187308017da0baa62c27962b87b6c5d))
* **dependencies:** adds rustls-native-certs to Cargo.lock and update reqwest features ([643c4ca](https://github.com/magentos-io/magentos/commit/643c4ca11289b7ce3f54b6aca6fc0d7555d2a045))
* **domain:** define task eligibility for task_next ([5e6c2ce](https://github.com/magentos-io/magentos/commit/5e6c2ce81445bc15420b983393caf778d0caf48b))
* **domain:** define what a push to a task branch may change ([9748eeb](https://github.com/magentos-io/magentos/commit/9748eebca13e66f0dbf1619bde9cd0ce46f65401))
* **downloader:** add downloader service and installation scripts for CLI client ([92737b0](https://github.com/magentos-io/magentos/commit/92737b0e21bac00e7c50d18e98a8e89590feb4f9))
* **harness:** add learn skill for end-of-session lessons ([00fda63](https://github.com/magentos-io/magentos/commit/00fda634d2fafa139d7e08bb6f6dee4af48f9ddb))
* **identity:** add the identity service with rotating signing keys ([b8af547](https://github.com/magentos-io/magentos/commit/b8af5479a9aaa8b839700870902ff4e58f0051a6))
* **identity:** allow bootstrap admins to sign in without invitation ([b0cc079](https://github.com/magentos-io/magentos/commit/b0cc079fa49231fc76989e3ccc349a77257f446e))
* **identity:** exchange agent keys and the operator token for access tokens ([61618f5](https://github.com/magentos-io/magentos/commit/61618f591cc18420ccdd55a9d2b95a7b0bd458f9))
* **identity:** sign in devices without a browser ([31297df](https://github.com/magentos-io/magentos/commit/31297dfb7db11b5a2e4f90034747d819bdfce146))
* **identity:** sign in with OIDC providers ([f68879f](https://github.com/magentos-io/magentos/commit/f68879ffe51938d92cb3897d994415073043b11b))
* **identity:** turn the operator token off once sign-in is configured ([a2e8b94](https://github.com/magentos-io/magentos/commit/a2e8b9457893e16a0f9cfbf13619b74b5fcffe9e))
* **infra:** run OpenBao in the local stack ([61918d4](https://github.com/magentos-io/magentos/commit/61918d479973967557a3acd1f789e26715256c86))
* **infra:** ship git and a mirror volume with the api ([89292d6](https://github.com/magentos-io/magentos/commit/89292d6649f56386ec1b3e498785e5c08ea2567d))
* **mcp:** add the task_next tool ([37c0078](https://github.com/magentos-io/magentos/commit/37c0078bfb2498bbe39d7b0dff9bf4c0ca3ac6ac))
* **mcp:** name the task branch to push ([f494242](https://github.com/magentos-io/magentos/commit/f494242b5100f805e6acaff980329b1588b3c84d))
* **providers:** add an OpenBao secret store ([7c36340](https://github.com/magentos-io/magentos/commit/7c36340f94a4cd84c2afe1ef71ccba7783b50ddf))
* **providers:** give git the connection's http authorization ([107106e](https://github.com/magentos-io/magentos/commit/107106e04ce33da53ef7a3e7afd8951932708975))
* refactors CircleCI configuration to separate steps for clarity ([ba77d6e](https://github.com/magentos-io/magentos/commit/ba77d6ed2464158771cbba939f40409b4c71359b))
* **runner:** add the runner crate with its configuration and prompt ([caf9ed6](https://github.com/magentos-io/magentos/commit/caf9ed680ccfea792abc3ac420a0aeb854aa7492))
* **runner:** decide when to renew a lease and how to retry ([7f2d9ff](https://github.com/magentos-io/magentos/commit/7f2d9ff37bbe1a2daea6a1e4f459d3d9e3030e40))
* **runner:** fetch and push through the git proxy ([985db59](https://github.com/magentos-io/magentos/commit/985db593aa4b268843a73f10326c717cdad7a8bc))
* **runner:** inject task secrets into checks and the harness ([b642aa1](https://github.com/magentos-io/magentos/commit/b642aa12b80b540da3497d69db589e66c1d61c34))
* **runner:** run one agent's session from claim to proposal ([74324a5](https://github.com/magentos-io/magentos/commit/74324a545b2cbf96ef01b7767adc1f19366197e5))
* **runner:** start harnesses and checks in worktrees ([6d9f875](https://github.com/magentos-io/magentos/commit/6d9f87500f8977b327f53b2493a60d0e4a016f69))
* **runner:** start one session per agent and recover earlier runs ([6b3ce09](https://github.com/magentos-io/magentos/commit/6b3ce09eb8d927f0d765201a842588a4533640ea))
* **storage:** check the lease before a push ([503dd54](https://github.com/magentos-io/magentos/commit/503dd548dc1bd472bc786ffa2de8f24755364020))
* **storage:** claim every outbox event of a destination ([90d30e4](https://github.com/magentos-io/magentos/commit/90d30e4f5551dd57641aebdb29a5cac923de922f))
* **storage:** claim the next eligible task in one transaction ([6ec4f5e](https://github.com/magentos-io/magentos/commit/6ec4f5e82830c23a2a7634cb5d42ac71a54eac4b))
* **storage:** index tasks in task_next order ([582caf4](https://github.com/magentos-io/magentos/commit/582caf4870f5d8972113c47d9e56ef9bf6765384))
* **storage:** keep secret metadata per scope ([485daf8](https://github.com/magentos-io/magentos/commit/485daf8cba19cbb253103e8464bcbfd636844715))
* **storage:** let agents carry tags ([62fd4b6](https://github.com/magentos-io/magentos/commit/62fd4b6742470c663c0a3ab9a184c3065d999f30))
* **storage:** record lapsed leases as events ([c49a6a0](https://github.com/magentos-io/magentos/commit/c49a6a0c3dccb16ca86a204c770292b0f67a98e4))
* **tui:** add a connections view that connects github by oauth ([d5a6e4a](https://github.com/magentos-io/magentos/commit/d5a6e4a5a36a90f5c472796f26097bb73420b090))
* updates CircleCI configuration for Rust project and add SonarCloud integration ([c9cc740](https://github.com/magentos-io/magentos/commit/c9cc7407b483b4f7078bee2380ac4d118647b512))
* updates SonarCloud orb version to 4.0.0 in CircleCI configuration ([fb2195b](https://github.com/magentos-io/magentos/commit/fb2195b4491e433b096a69b14231c9f7bfff1f54))
* **web:** sign in to the console through identity providers ([e1a2823](https://github.com/magentos-io/magentos/commit/e1a282375edd3caf1e3b97be05cd15a9e9f50874))
* **worker:** publish every event to NATS JetStream ([3e47ad7](https://github.com/magentos-io/magentos/commit/3e47ad784342ccbf8e0df199248f25926140f6f8))
* **xtask:** filter step output and fix web tests on windows ([863d1e6](https://github.com/magentos-io/magentos/commit/863d1e662eab077cd938fbd3114847c54c9db32c))


### BREAKING CHANGES

* POST /v1/users and PATCH /v1/users/{id} are removed; use POST and PATCH /identity/v1/users. magentos users create now takes --email. User names are no longer unique.
* the API needs MAGENTOS_IDENTITY_URL and ignores MAGENTOS_OPERATOR_TOKEN, which the identity service now reads. /v1/agents/{id}/tokens and /v1/agent-tokens/{id} are now under /identity/v1. Run magentos-identity import to keep existing agent keys.
* X-Magentos-User is ignored, magentos users use/current/clear and get --mine are removed, and groups add-member/remove-member require --user-id.

# [1.18.0](https://github.com/magentos-io/magentos/compare/v1.17.1...v1.18.0) (2026-11-16)


### Features

* **api:** describe tasks, show attempt history, and add init and enroll ([b562af1](https://github.com/magentos-io/magentos/commit/b562af1140479d5643bd62eddff156ae99389726))

## [1.17.1](https://github.com/magentos-io/magentos/compare/v1.17.0...v1.17.1) (2026-11-16)


### Bug Fixes

* **infra:** detect a commit without message in linear time in the guard ([68b2943](https://github.com/magentos-io/magentos/commit/68b2943663ad49dce8eb26ebf939d6b2cac021f8))

# [1.17.0](https://github.com/magentos-io/magentos/compare/v1.16.0...v1.17.0) (2026-11-12)


### Features

* **api:** read repository code and add web and device oauth ([474ef5e](https://github.com/magentos-io/magentos/commit/474ef5ede50ce652c42b45c492497d0aa86ac25f))
* **web:** add connections and code screens ([faf431d](https://github.com/magentos-io/magentos/commit/faf431d5a409590d4e1547a3a60cbf927d490d7f))

# [1.16.0](https://github.com/magentos-io/magentos/compare/v1.15.0...v1.16.0) (2026-11-11)


### Features

* **contracts:** export the review, dependency, and report types to ts ([94417d5](https://github.com/magentos-io/magentos/commit/94417d51786801fb2b035743f5c91df59b05eb0c))
* **contracts:** give tasks, changes, agents, and tokens an mrn ([21b2791](https://github.com/magentos-io/magentos/commit/21b27911608ed05f0b328fa37de8ad0c879d4eea))
* **web:** review changes, requeue tasks, and manage agents ([cc673d3](https://github.com/magentos-io/magentos/commit/cc673d34f35761705b229f8b42e562a2ff8a6d6c))

# [1.15.0](https://github.com/magentos-io/magentos/compare/v1.14.0...v1.15.0) (2026-11-11)


### Features

* **web:** add the browser console served by the api ([0e04838](https://github.com/magentos-io/magentos/commit/0e048385d29e67dc82aae0366de48372cbac356d))

# [1.14.0](https://github.com/magentos-io/magentos/compare/v1.13.0...v1.14.0) (2026-11-11)


### Features

* **catalog:** rename and move resources across api, cli, and console ([aaaa0a8](https://github.com/magentos-io/magentos/commit/aaaa0a88929a77de3c4f827072d99192073ae1da))
* **tui:** add the operator console's review, report, and fleet views ([912f6ba](https://github.com/magentos-io/magentos/commit/912f6bae34d952293af61665eab1c6788699f72f))

# [1.13.0](https://github.com/magentos-io/magentos/compare/v1.12.0...v1.13.0) (2026-11-11)


### Features

* **mcp:** serve the agent tools over streamable http ([42bf321](https://github.com/magentos-io/magentos/commit/42bf321afa0db17e4801263a6cba80bc30259589))

# [1.12.0](https://github.com/magentos-io/magentos/compare/v1.11.0...v1.12.0) (2026-11-11)


### Features

* **api:** cap leases per project and say when to renew ([ccbcd6e](https://github.com/magentos-io/magentos/commit/ccbcd6ed8fd8d00c6e50010ee256ffc170bf8324))
* **mcp:** help weaker tool-callers recover from their mistakes ([de5717f](https://github.com/magentos-io/magentos/commit/de5717f33a1b7d8e079df8aa665865aa224e9f58))

# [1.11.0](https://github.com/magentos-io/magentos/compare/v1.10.0...v1.11.0) (2026-11-10)


### Features

* **api:** page task lists and filter tasks and changes by project ([695572d](https://github.com/magentos-io/magentos/commit/695572d72113841119817eef9f09ef38f28e921d))
* **tui:** scope the console to a project or repository ([05f451f](https://github.com/magentos-io/magentos/commit/05f451fba7db6b0152d2ece8a0398e9d114fdaa3))

# [1.10.0](https://github.com/magentos-io/magentos/compare/v1.9.0...v1.10.0) (2026-11-10)


### Features

* **api:** record the harness and model an agent runs on ([cee68df](https://github.com/magentos-io/magentos/commit/cee68dfebe78cb80d00ed90dc0c96e198757cdf4))

# [1.9.0](https://github.com/magentos-io/magentos/compare/v1.8.0...v1.9.0) (2026-11-10)


### Bug Fixes

* fixes help command ([a38a167](https://github.com/magentos-io/magentos/commit/a38a167a9b0206e1538487108f44555842c40d69))
* **tui:** keep the selection on the same task across updates ([a859a44](https://github.com/magentos-io/magentos/commit/a859a44ecb610c9ffca2675e8d2bb0c56f992d87))


### Features

* **client:** extract shared api client crate ([d34c958](https://github.com/magentos-io/magentos/commit/d34c9589e5904870a7324b8aac077635c44c67a8))
* **tui:** adds Client/TUI foundaton ([ce11d45](https://github.com/magentos-io/magentos/commit/ce11d45cf3046048adaf60c328d1626a7e909b3f))
* **tui:** show task tags and change details, copy ids ([1ffbfc6](https://github.com/magentos-io/magentos/commit/1ffbfc60c406799e86224ddff10343bda02dee7b))

# [1.8.0](https://github.com/magentos-io/magentos/compare/v1.7.0...v1.8.0) (2026-11-10)


### Features

* adds SSE keep up-to-date connection ([d0e8e2a](https://github.com/magentos-io/magentos/commit/d0e8e2acc5705d0dfe5c02c70140d39c7e355e0c))
* **cli:** adds CLI::logs::watch command ([db8420c](https://github.com/magentos-io/magentos/commit/db8420c5b72e6979855d002ad4edaa81c8e17f89))

# [1.7.0](https://github.com/magentos-io/magentos/compare/v1.6.0...v1.7.0) (2026-11-10)


### Bug Fixes

* **mcp:** describe the last lease that task_get returns ([59f301c](https://github.com/magentos-io/magentos/commit/59f301ca70eb9513040e1500e48a8c7dc7d3ea78))


### Features

* **api:** list a task's changes ([4fd6bbf](https://github.com/magentos-io/magentos/commit/4fd6bbf160b4bae9dbe8aea9be989d1959f0f3d3))
* **mcp:** add the magentos-mcp stdio server ([a238162](https://github.com/magentos-io/magentos/commit/a2381628423d806afbad16b5fba1e91b1c3576f4))
* **worker:** adds the outbox worker ([9309153](https://github.com/magentos-io/magentos/commit/9309153e40be1b603bff6d761783ff7428cf9445))

# [1.6.0](https://github.com/magentos-io/magentos/compare/v1.5.0...v1.6.0) (2026-11-08)


### Bug Fixes

* **contracts:** reject token credentials that carry line breaks ([b24ed41](https://github.com/magentos-io/magentos/commit/b24ed4180947511e206a05740710958849ac8dbc))


### Features

* **api:** authenticate agents with project-scoped tokens ([1d47f58](https://github.com/magentos-io/magentos/commit/1d47f58109d8f5e21878c8cec917f6087057df99))
* **api:** change the connection a repository uses ([72e7986](https://github.com/magentos-io/magentos/commit/72e7986f48a8b6c3fca88df5960a5fe2584deb39))
* **api:** propose changes verified against the git host ([c1bea0d](https://github.com/magentos-io/magentos/commit/c1bea0d52a0226560426ead7177f2868d9dc5a84))

# [1.5.0](https://github.com/magentos-io/magentos/compare/v1.4.0...v1.5.0) (2026-11-03)


### Features

* adds logging system ([3ca2308](https://github.com/magentos-io/magentos/commit/3ca230822ee1021d89a5fe87ea4c4153c2323093))
* **api:** add nested groups, resource tags, and user selection ([95b0857](https://github.com/magentos-io/magentos/commit/95b0857d21475a46dc001e4afd77c0c27f5d8a9f))

# [1.4.0](https://github.com/magentos-io/magentos/compare/v1.3.0...v1.4.0) (2026-11-03)


### Features

* **providers:** add github issue reads and discovery endpoints ([a1de6d9](https://github.com/magentos-io/magentos/commit/a1de6d92fb67f8c08179638db30ee60c0c6fada8))

# [1.3.0](https://github.com/magentos-io/magentos/compare/v1.2.1...v1.3.0) (2026-11-03)


### Features

* **domain:** add jira adapter and tracker connection foundations ([8969ffc](https://github.com/magentos-io/magentos/commit/8969ffcd383e3b60f1f2feff25bd381ec2cfabcc))

## [1.2.1](https://github.com/magentos-io/magentos/compare/v1.2.0...v1.2.1) (2026-11-03)


### Bug Fixes

* **contracts:** allow missing owners for legacy projects ([f12cd54](https://github.com/magentos-io/magentos/commit/f12cd541b958f9118bea806967a3f02a5f9a410d))

# [1.2.0](https://github.com/magentos-io/magentos/compare/v1.1.0...v1.2.0) (2026-11-03)


### Features

* **api:** add force-gated delete and resource tree endpoints ([3418bd9](https://github.com/magentos-io/magentos/commit/3418bd96185012f2c588377074a39844849149bc))
* **api:** add resource get/list endpoints and cli reads ([c422270](https://github.com/magentos-io/magentos/commit/c42227042db7b33ed25d94a7430dc3659b806821))

# [1.1.0](https://github.com/magentos-io/magentos/compare/v1.0.0...v1.1.0) (2026-11-02)


### Features

* **api:** add github oauth localhost callback flow ([c22220d](https://github.com/magentos-io/magentos/commit/c22220def68bc0b8d8b3928bf5a7ab4076596984))
* **api:** link tasks to git connections with fenced leases ([0895a3c](https://github.com/magentos-io/magentos/commit/0895a3c9fe101e621391803175e233d67b847c12))

# 1.0.0 (2026-11-02)


### Features

* adds .gitignore file ([54d81ec](https://github.com/magentos-io/magentos/commit/54d81ecdb83ac1d9acad45066c06d8e0a54d8738))
* adds project foundation ([ac449bf](https://github.com/magentos-io/magentos/commit/ac449bf4b5107c478b3e2bd284b14c7bddab2e83))
* adds README file ([f0ad32f](https://github.com/magentos-io/magentos/commit/f0ad32f2ed12271baabb3aaeddbf7a482bd0db56))
* **api:** add ownership and connection primitives ([373caea](https://github.com/magentos-io/magentos/commit/373caeaf3f950e5cb729fb9025c45fd3fce9c3a3))
* **cli:** add versioned command handlers and api client ([a6b5a53](https://github.com/magentos-io/magentos/commit/a6b5a5333fc93b56150506c01755c5664dda9d44))
* **contracts:** support extensible connection providers ([966080d](https://github.com/magentos-io/magentos/commit/966080d0e3e741e24cf80d5a0716892264b79cb8))
* **core:** establish versioned control-plane foundation ([e388c54](https://github.com/magentos-io/magentos/commit/e388c544215cfb721810b1543004f2fa545aec62))
* edits README file ([88854e5](https://github.com/magentos-io/magentos/commit/88854e597abbe6a7c9a6ade1c33e39d8c53234b0))
* **storage:** add idempotent transactional command foundation ([c4181bf](https://github.com/magentos-io/magentos/commit/c4181bf78f4c8238304e407f9a12b8315bd06031))
