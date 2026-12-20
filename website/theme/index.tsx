// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import React from 'react';
import { Layout as DefaultLayout } from '@rspress/core/theme-original';

import { HomePage } from './HomePage';
import { SiteFooter } from './SiteFooter';

// The default Layout resolves HomeLayout through this module (the `@theme`
// alias), so exporting our HomePage as HomeLayout replaces the stock
// hero/features home page; the `bottom` slot renders the footer site-wide.
export const Layout = (): React.ReactElement => <DefaultLayout bottom={<SiteFooter />} />;
export { HomePage as HomeLayout };

// The navbar holds the site's few links and no search box; the default one is
// drawn even when `search` is off in the config.
export const Search = (): null => null;

export * from '@rspress/core/theme-original';
