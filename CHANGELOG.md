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
