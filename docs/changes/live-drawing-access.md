# Connecting an agent to a running editor

Create an empty `skill` directory. Run the command shown below from its parent directory to generate the MCP setup instructions. The first capture shows the instructions on macOS at `28549c6ebf`. The next shows the generated instructions with Windows support and the session switch.

The final capture summarizes macOS checks of live tab access, transport, external file changes and the local Assistant. See [attaching to the open window](../agent-api.md#attaching-to-the-open-window) for the approval steps.

![The old setup instructions require a launch variable and cover macOS and Linux](../images/pr-reviews/stack-agent/connection-before.png)

![The updated instructions list macOS, Windows and Linux and describe the approval prompt](../images/pr-reviews/stack-agent/connection-after.png)

![macOS checks of tab permissions, transport, file changes and local proposals](../images/pr-reviews/stack-agent/tests.png)
