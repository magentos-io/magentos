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
