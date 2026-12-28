import { Fragment, useCallback, useEffect, useId, useRef, useState } from 'react';
import type { KeyboardEvent, ReactNode } from 'react';
import { AppIcon } from './AppIcon';
import type { PopoverMenuItem } from './PopoverMenuItem';

export function PopoverMenu({
  items,
  triggerClassName,
  triggerAriaLabel,
  triggerTestId,
  triggerBusy = false,
  triggerContent,
}: {
  items: PopoverMenuItem[];
  triggerClassName: string;
  triggerAriaLabel?: string;
  triggerTestId?: string;
  triggerBusy?: boolean;
  triggerContent: ReactNode;
}) {
  const reactId = useId().replace(/:/g, '');
  const triggerId = `menu-trig-${reactId}`;
  const menuId = `menu-pop-${reactId}`;
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const popoverRef = useRef<HTMLDivElement | null>(null);
  const groupRef = useRef<HTMLDivElement | null>(null);
  const enterOnOpenRef = useRef(false);
  const [expanded, setExpanded] = useState(false);

  const supportsCommand =
    typeof HTMLButtonElement !== 'undefined' &&
    'commandForElement' in HTMLButtonElement.prototype;
  const supportsPopover =
    typeof HTMLElement !== 'undefined' && Object.hasOwn(HTMLElement.prototype, 'popover');
  const supportsFocusgroup =
    typeof HTMLElement !== 'undefined' && 'focusGroup' in HTMLElement.prototype;
  const supportsAnchor =
    typeof CSS !== 'undefined' &&
    typeof CSS.supports === 'function' &&
    CSS.supports('position-area: block-end');

  const positionMenuFallback = useCallback(() => {
    if (supportsAnchor) return;
    const trigger = triggerRef.current;
    const menu = popoverRef.current;
    if (!trigger || !menu) return;
    const rect = trigger.getBoundingClientRect();
    const mw = Math.max(menu.offsetWidth || 216, 210);
    const mh = menu.offsetHeight || 180;
    let left = rect.right - mw;
    if (left < 12) left = Math.max(12, rect.left);
    if (left + mw > window.innerWidth - 12) left = window.innerWidth - mw - 12;
    let top = rect.bottom + 6;
    if (top + mh > window.innerHeight - 12) top = Math.max(12, rect.top - mh - 6);
    menu.style.left = `${left}px`;
    menu.style.top = `${top}px`;
  }, [supportsAnchor]);

  const closeMenu = useCallback(
    (restoreFocus = false) => {
      const pop = popoverRef.current;
      if (supportsPopover && pop) {
        try {
          if (pop.matches(':popover-open')) {
            pop.hidePopover();
          }
        } catch {
          // Ignore popover hide errors in non-browser engines
        }
      }
      setExpanded(false);
      if (restoreFocus) {
        triggerRef.current?.focus();
      }
    },
    [supportsPopover],
  );

  const focusFirstEnabledItem = useCallback(() => {
    const group = groupRef.current;
    if (!group) return;
    const first = Array.from(group.querySelectorAll<HTMLButtonElement>('button')).find(
      (btn) => !btn.disabled && btn.getAttribute('aria-disabled') !== 'true',
    );
    first?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    const pop = popoverRef.current;
    if (!pop || !supportsPopover) return;

    const handleToggle = (ev: Event) => {
      const toggleEv = ev as Event & { newState?: string };
      const isOpen = toggleEv.newState === 'open';
      setExpanded(isOpen);
      if (isOpen) {
        positionMenuFallback();
        if (enterOnOpenRef.current) {
          enterOnOpenRef.current = false;
          focusFirstEnabledItem();
        }
      }
    };

    pop.addEventListener('toggle', handleToggle);
    return () => {
      pop.removeEventListener('toggle', handleToggle);
    };
  }, [supportsPopover, positionMenuFallback, focusFirstEnabledItem]);

  useEffect(() => {
    if (!expanded) return;
    positionMenuFallback();

    const handleOutsidePointer = (ev: PointerEvent) => {
      if (supportsPopover) return;
      const target = ev.target as Node | null;
      if (
        target &&
        !popoverRef.current?.contains(target) &&
        !triggerRef.current?.contains(target)
      ) {
        closeMenu(false);
      }
    };

    const handleFocusIn = (ev: FocusEvent) => {
      const target = ev.target as Node | null;
      if (
        target &&
        !popoverRef.current?.contains(target) &&
        !triggerRef.current?.contains(target)
      ) {
        closeMenu(false);
      }
    };

    document.addEventListener('pointerdown', handleOutsidePointer);
    document.addEventListener('focusin', handleFocusIn);
    return () => {
      document.removeEventListener('pointerdown', handleOutsidePointer);
      document.removeEventListener('focusin', handleFocusIn);
    };
  }, [expanded, supportsPopover, positionMenuFallback, closeMenu]);

  const handleTriggerClick = () => {
    if (supportsCommand) return;
    const pop = popoverRef.current;
    const trigger = triggerRef.current;
    if (!pop || !trigger) return;

    if (supportsPopover) {
      try {
        if (pop.matches(':popover-open')) {
          pop.hidePopover();
        } else {
          try {
            (pop as HTMLDivElement & { showPopover: (opts?: { source?: Element }) => void }).showPopover(
              { source: trigger },
            );
          } catch {
            pop.showPopover();
          }
          positionMenuFallback();
        }
      } catch {
        setExpanded((prev) => !prev);
      }
    } else {
      setExpanded((prev) => {
        const next = !prev;
        if (next && enterOnOpenRef.current) {
          enterOnOpenRef.current = false;
          window.setTimeout(focusFirstEnabledItem, 0);
        }
        return next;
      });
    }
  };

  const handleTriggerKeyDown = (ev: KeyboardEvent<HTMLButtonElement>) => {
    if (ev.key === 'ArrowDown') {
      ev.preventDefault();
      if (expanded) {
        focusFirstEnabledItem();
      } else {
        enterOnOpenRef.current = true;
        triggerRef.current?.click();
      }
    } else if (ev.key === 'Enter' || ev.key === ' ') {
      if (!expanded) {
        enterOnOpenRef.current = true;
      }
    } else if (ev.key === 'Escape' && expanded) {
      ev.preventDefault();
      closeMenu(true);
    }
  };

  const handleGroupKeyDown = (ev: KeyboardEvent<HTMLDivElement>) => {
    if (ev.key === 'Escape') {
      ev.preventDefault();
      ev.stopPropagation();
      closeMenu(true);
      return;
    }
    if (ev.key === 'Tab') {
      closeMenu(false);
      return;
    }
    if (supportsFocusgroup) return;
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(ev.key)) return;

    const group = groupRef.current;
    if (!group) return;
    const enabledItems = Array.from(group.querySelectorAll<HTMLButtonElement>('button')).filter(
      (btn) => !btn.disabled && btn.getAttribute('aria-disabled') !== 'true',
    );
    if (enabledItems.length === 0) return;
    const currentIndex = enabledItems.indexOf(document.activeElement as HTMLButtonElement);
    const nextIndex =
      ev.key === 'Home'
        ? 0
        : ev.key === 'End'
          ? enabledItems.length - 1
          : currentIndex < 0
            ? 0
            : (currentIndex + (ev.key === 'ArrowUp' ? -1 : 1) + enabledItems.length) %
              enabledItems.length;
    ev.preventDefault();
    ev.stopPropagation();
    enabledItems[nextIndex].focus({ preventScroll: true });
  };

  const triggerCommandProps = supportsCommand
    ? ({ commandfor: menuId, command: 'toggle-popover' } as Record<string, unknown>)
    : {};

  const popoverAttrs = supportsPopover
    ? ({ popover: 'auto' } as Record<string, unknown>)
    : { hidden: !expanded };

  return (
    <>
      <button
        ref={triggerRef}
        id={triggerId}
        type="button"
        className={triggerClassName}
        aria-haspopup="menu"
        aria-expanded={expanded}
        aria-controls={menuId}
        aria-label={triggerAriaLabel}
        aria-busy={triggerBusy || undefined}
        data-testid={triggerTestId}
        onClick={handleTriggerClick}
        onKeyDown={handleTriggerKeyDown}
        {...triggerCommandProps}
      >
        {triggerContent}
      </button>
      <div ref={popoverRef} id={menuId} className="rec-menu-popover" {...popoverAttrs}>
        <div
          ref={groupRef}
          aria-labelledby={triggerId}
          role={supportsFocusgroup ? undefined : 'menu'}
          onKeyDown={handleGroupKeyDown}
          {...({ focusgroup: 'menu nomemory' } as Record<string, unknown>)}
        >
          {items.map((item) => (
            <Fragment key={item.id}>
              {item.separatorBefore ? <hr aria-hidden="true" /> : null}
              <button
                type="button"
                className={
                  [item.danger ? 'menu-danger' : '', item.active ? 'menu-active' : '']
                    .filter(Boolean)
                    .join(' ') || undefined
                }
                disabled={item.disabled}
                role={supportsFocusgroup ? undefined : 'menuitem'}
                aria-current={item.active ? 'true' : undefined}
                data-testid={item.testId}
                onClick={() => {
                  closeMenu(false);
                  item.onSelect();
                }}
              >
                {item.icon ? <AppIcon name={item.icon} size="15px" /> : null}
                <span>{item.label}</span>
              </button>
            </Fragment>
          ))}
        </div>
      </div>
    </>
  );
}
