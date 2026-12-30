<template>
  <div class="promptCard nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop @contextmenu.stop>
    <slot />
  </div>
</template>

<style scoped lang="scss">
.promptCard {
  box-sizing: border-box;
  padding: 14px 16px 12px;
  border-radius: var(--uiRadiusMd);
  background: var(--uiMaterialGlass);
  backdrop-filter: blur(16px) saturate(140%);
  -webkit-backdrop-filter: blur(16px) saturate(140%);
  color: var(--uiTextPrimary);
  box-shadow: var(--uiShadowFloat);
  :deep(.referenceHint) {
    margin: var(--uiSpace8) 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
  }

  :deep(.promptFooter) {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    gap: var(--uiSpace12);

    .modelSelect {
      width: 190px;
      min-width: 0;

      & .el-select__wrapper {
        gap: var(--uiSpace6);
        padding: 0;
        box-shadow: none;
        background: transparent;
      }
    }

    .generationActions {
      display: flex;
      align-items: center;
      gap: var(--uiSpace8);
      margin-left: auto;

      .sendButton {
        width: 32px;
        height: 32px;
        margin-left: 0;
        padding: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrandFill) !important;
        color: var(--uiTextOnBrand) !important;
        box-shadow: none !important;

        &:hover:not(:disabled):not(.is-disabled) {
          background: color-mix(in srgb, var(--uiBrandFill) 92%, var(--uiTextOnBrand)) !important;
          color: var(--uiTextOnBrand) !important;
        }

        &:active:not(:disabled):not(.is-disabled),
        &:focus-visible:not(:disabled):not(.is-disabled) {
          background: var(--uiBrandFillPressed) !important;
          color: var(--uiTextOnBrand) !important;
        }
      }
    }
  }
}
</style>
