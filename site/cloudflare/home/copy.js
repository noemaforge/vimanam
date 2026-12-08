const copyButton = document.querySelector('[data-copy]');

if (navigator.clipboard && copyButton) {
  copyButton.hidden = false;
  copyButton.addEventListener('click', async () => {
    const command = document.getElementById(copyButton.dataset.copy);
    try {
      await navigator.clipboard.writeText(command.textContent);
      copyButton.textContent = 'Copied';
    } catch {
      const selection = window.getSelection();
      selection.selectAllChildren(command);
      copyButton.textContent = 'Selected';
    }
  });
}
