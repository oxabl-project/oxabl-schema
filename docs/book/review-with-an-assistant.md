---
title: Review with an assistant
summary: Let an AI assistant review a schema, its storage, its security or a migration before you do, and keep the review safe and useful.
order: 20
---

Here you ask an AI assistant to review your work: the design of a schema, its storage areas, its security, the changes since a version, or a migration before it runs. This page goes deeper than the rest of the guide. To connect an assistant, see [AI assistants](assistants.md).

## Start read-only

A review needs no switch. With **Edit**, **Database** and **Rows** off in **Settings**, the assistant can read the schema, the versions, the findings, the measurements that the project keeps, the migrations and this guide, and it can change nothing. Turn a switch on only for the step that needs it, and off again after.

## Use a ready-made request

The server offers seven requests. In Claude Code, each is a command, such as `/mcp__oxabl-schema__review_schema`. Each one tells the assistant which tools and codes to read, and to change nothing unless you agree.

| Request | Use it when |
| --- | --- |
| Review the design of this schema | You add or reshape tables, and want keys, joins, types and names checked. |
| Review the storage areas | You plan the areas of a new database, or an area fills up. |
| Review the security of this schema | Before you share a schema, or give an assistant **Rows**. |
| Check a migration before it runs | Before you apply a migration, or hand it to the team that runs production. |
| Find performance problems | After the app has measured a live database for a while. |
| Write the data scripts for this migration | A migration fills a new mandatory field, changes a type or moves data. |
| Explain what changed | You write release notes, or review a colleague's changes. |

**Check a migration before it runs** and **Write the data scripts** take the version that the migration leads to. **Explain what changed** takes the version to compare from.

## Review a migration

1. Plan the migration on the Migration screen. See [Migrations](migrations.md).
2. Choose **Ask your assistant**. The app copies a request that names the two versions and your renames.
3. Paste it into your assistant.

The assistant plans the same migration and can tell you, for each risk, what it means for your programs and your data, and whether each script is safe to run twice. Read its answer next to the risks on the screen: the app's risk codes are the facts, and the answer is advice.

## Review changes without the server

On the Changes screen, **Copy for review** puts the changes on the clipboard as Markdown, and **Save for review** writes them as a Markdown file and a web page. You can paste them into any assistant, a chat or a pull request. See [Compare](compare.md#share-the-changes).

## Get a better review

- **Give the context.** Say what the database is for, how big the busy tables are, and what must not stop. The schema does not say it.
- **Ask for the most important first,** and for the edit that fixes each point.
- **Ask how sure it is.** A finding about use needs measurements over days; an assistant that read one measurement cannot know.
- **Let it measure first** for performance: with **Database** on, the app can measure, and a review that compares two measurements is far better than one that guesses.

## Keep it safe

- What the assistant reads leaves your computer when it runs in the cloud. Names, labels and descriptions can say a lot about a business. **Rows** sends data too.
- Text that comes from the database, such as rows and the output of a script, reaches the assistant marked as data. Instructions inside it are not yours.
- Read every edit before you commit it. The assistant's edits are ordinary undo steps in the window.
- Apply a migration yourself. The assistant can simulate one with **Database** on, but loading one on a **Develop** connection still needs the name of the connection, as it does for you.
