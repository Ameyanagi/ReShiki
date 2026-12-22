# Reading recorded steps in the Reactions inspector

Open the [two-arrow drawing](../../tests/fixtures/chemdraw-arrows/reaction-source.rsk) and choose Reactions. The first capture shows the role editor on main at `28549c6ebf`. The second shows the same drawing after **Preview notebook** in the integrated development build. Both use the desktop software renderer at the same scale.

The intermediate belongs to two recorded steps. Selecting one step lets you inspect its objects without changing the roles. After an edit, refresh the preview before saving the JSON.

![The original Reactions inspector shows the two arrows and their assigned roles](../images/pr-reviews/stack-notebook/inspector-before.png)

![The notebook preview lists recorded steps for the same drawing](../images/pr-reviews/stack-notebook/inspector-after.png)
