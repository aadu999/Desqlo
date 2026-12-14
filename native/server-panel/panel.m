#import <Cocoa/Cocoa.h>
#import <ApplicationServices/ApplicationServices.h>
#include "forms.h"
@interface Controller:NSObject<NSWindowDelegate>
@end
static Controller *controller;
static NSWindow *window;
static NSTextField *state,*url;
static NSTextView *output;
static NSTabView *tabs;
static NSStackView *box,*buttons;
static NSControl *entries[8][5];
static NSTextField *label(NSString *title,int size,BOOL bold){
    NSTextField *l=[NSTextField wrappingLabelWithString:title];
    l.font=[NSFont systemFontOfSize:size weight:bold?NSFontWeightSemibold:NSFontWeightRegular];
    l.preferredMaxLayoutWidth=636;
    return l;
}
static void width(NSView *v,int n){[v.widthAnchor constraintEqualToConstant:n].active=YES;}
static void tab(const char *title,const char *hint){
    page++;
    NSTabViewItem *item=[[NSTabViewItem alloc] initWithIdentifier:@(page)];item.label=@(title);
    NSView *container=[NSView new];item.view=container;
    [tabs addTabViewItem:item];
    NSTextField *description=label(@(hint),13,NO);width(description,620);
    box=[NSStackView stackViewWithViews:@[description]];
    box.orientation=NSUserInterfaceLayoutOrientationVertical;
    box.alignment=NSLayoutAttributeLeading;box.spacing=11;
    box.translatesAutoresizingMaskIntoConstraints=NO;
    [container addSubview:box];
    [box.topAnchor constraintEqualToAnchor:container.topAnchor constant:16].active=YES;
    [box.leadingAnchor constraintEqualToAnchor:container.leadingAnchor constant:16].active=YES;
}
static void row(void){
    buttons=[NSStackView new];buttons.orientation=NSUserInterfaceLayoutOrientationHorizontal;
    buttons.spacing=8;[box addArrangedSubview:buttons];
}
static NSButton *make(NSString *s,SEL action,int tag){
    NSButton *b=[NSButton buttonWithTitle:s target:controller action:action];b.tag=tag;return b;
}
static void bindfield(int i,const char *title,NSControl *field,int browse){
    row();NSTextField *l=label(@(title),13,YES);width(l,144);
    [buttons addArrangedSubview:l];[buttons addArrangedSubview:field];
    width(field,browse?365:455);entries[page][i]=field;
    [field setAccessibilityLabel:@(title)];
    if(browse)[buttons addArrangedSubview:make(@"Browse",@selector(browse:),browse*10+i)];
}
static void field(int i,const char *title,const char *initial,int kind){
    NSTextField *e=kind==1?[NSSecureTextField new]:[NSTextField new];
    e.stringValue=@(initial);e.cell.scrollable=YES;e.cell.wraps=NO;
    bindfield(i,title,e,kind>1?kind:0);
}
static void choice(int i,const char *title,const char *values){
    NSPopUpButton *popup=[NSPopUpButton new];[popup addItemsWithTitles:[@(values) componentsSeparatedByString:@"|"]];
    bindfield(i,title,popup,0);
}
static void button(int n,const char *title){
    [buttons addArrangedSubview:make(@(title),@selector(click:),n)];
}
static int current(void){return (int)[tabs indexOfTabViewItem:tabs.selectedTabViewItem];}
@implementation Controller
- (void)tick:(NSTimer *)unused {refresh(context);}
- (void)windowWillClose:(NSNotification *)unused {[NSApp stop:nil];}
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)sender{
    [NSApp stop:nil];return NSTerminateCancel;
}
- (void)browse:(NSButton *)sender{
    NSOpenPanel *picker=[NSOpenPanel openPanel];
    picker.canChooseDirectories=sender.tag/10==2;picker.canChooseFiles=!picker.canChooseDirectories;
    if([picker runModal]==NSModalResponseOK)entries[current()][sender.tag%10].stringValue=picker.URL.path;
}
- (void)click:(NSButton *)sender{
    if(busy)return;
    int n=(int)sender.tag,tab=current();
    if(n==50){
        NSAlert *alert=[NSAlert new];
        BOOL screen=CGPreflightScreenCaptureAccess(),input=AXIsProcessTrusted();
        alert.messageText=@"Mac permissions";
        alert.informativeText=screen&&input?@"Screen Recording and Accessibility are enabled.":
            screen?@"Enable Accessibility for Desqlo Agent, then reopen it.":@"Enable Screen & System Audio Recording for Desqlo Agent, then reopen it.";
        [alert addButtonWithTitle:@"Done"];
        if(!screen||!input)[alert addButtonWithTitle:@"Open Settings"];
        if([alert runModal]==NSAlertSecondButtonReturn){
            NSString *path=[@"x-apple.systempreferences:com.apple.preference.security?Privacy_" stringByAppendingString:screen?@"Accessibility":@"ScreenCapture"];
            [[NSWorkspace sharedWorkspace] openURL:[NSURL URLWithString:path]];
        }
        return;
    }
    const char *msg=confirmation(n);
    if(msg){
        NSAlert *alert=[NSAlert new];alert.messageText=sender.title;alert.informativeText=@(msg);
        [alert addButtonWithTitle:@"Cancel"];[alert addButtonWithTitle:@"Continue"];
        if([alert runModal]!=NSAlertSecondButtonReturn)return;
    }
    const char *args[5];NSString *strings[5];
    for(int i=0;i<5;i++){
        NSControl *e=entries[tab][i];
        strings[i]=[e isKindOfClass:NSPopUpButton.class]?[(NSPopUpButton*)e titleOfSelectedItem]:e.stringValue;
        args[i]=strings[i]?strings[i].UTF8String:"";
    }
    perform(context,n,args);
    for(int i=0;i<5;i++)if([entries[tab][i] isKindOfClass:NSSecureTextField.class])entries[tab][i].stringValue=@"";
}
@end
void update_panel(const char *s,const char *u,const char *d){
    state.stringValue=@(s);url.stringValue=@(u);output.string=@(d);
    busy=[output.string isEqualToString:@"Working…"];
}
void show_qr(const char *v,const char *description,const unsigned char *pixels,int size,int verify){
    NSAlert *alert=[NSAlert new];alert.messageText=verify?@"Verify browser":@"Pair device";
    alert.informativeText=@(description);
    [alert addButtonWithTitle:verify?@"Cancel":@"Done"];
    if(verify)[alert addButtonWithTitle:@"Verify and pair"];
    int scale=280/size,w=size*scale;
    NSBitmapImageRep *rep=[[NSBitmapImageRep alloc]initWithBitmapDataPlanes:NULL pixelsWide:w pixelsHigh:w bitsPerSample:8 samplesPerPixel:1 hasAlpha:NO isPlanar:NO colorSpaceName:NSDeviceWhiteColorSpace bytesPerRow:w bitsPerPixel:8];
    for(int y=0;y<w;y++)for(int x=0;x<w;x++)rep.bitmapData[y*w+x]=pixels[(y/scale)*size+x/scale];
    NSImage *img=[[NSImage alloc]initWithSize:NSMakeSize(w,w)];[img addRepresentation:rep];
    NSView *view=[[NSView alloc]initWithFrame:NSMakeRect(0,0,380,w+128)];
    NSImageView *image=[[NSImageView alloc]initWithFrame:NSMakeRect((380-w)/2,128,w,w)];image.image=img;[view addSubview:image];
    NSTextField *value=label(@(v),12,NO);value.selectable=YES;value.lineBreakMode=NSLineBreakByCharWrapping;
    value.frame=NSMakeRect(0,34,380,86);[view addSubview:value];
    NSSecureTextField *code=[[NSSecureTextField alloc]initWithFrame:NSMakeRect(0,0,380,26)];
    if(verify){code.placeholderString=@"Six-digit authenticator code";[view addSubview:code];}
    alert.accessoryView=view;alert.window.sharingType=NSWindowSharingNone;
    if(verify)alert.window.initialFirstResponder=code;
    NSTimer *timer=[NSTimer timerWithTimeInterval:verify?180:300 repeats:NO block:^(NSTimer *unused){[NSApp abortModal];}];
    [[NSRunLoop mainRunLoop] addTimer:timer forMode:NSModalPanelRunLoopMode];
    NSModalResponse result=[alert runModal];[timer invalidate];
    const char *args[5]={code.stringValue.UTF8String,"","","",""};
    perform(context,verify && result==NSAlertSecondButtonReturn?26:28,args);
}
void show_panel(void *data,int agent,const char *h,const char *uuid,const char *port){
    @autoreleasepool{
        context=data;[NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        controller=[Controller new];NSApp.delegate=(id)controller;
        int height=agent?642:552;
        window=[[NSWindow alloc]initWithContentRect:NSMakeRect(0,0,714,height) styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable backing:NSBackingStoreBuffered defer:NO];
        window.title=agent?@"Desqlo Agent":@"Desqlo Server";window.delegate=controller;window.releasedWhenClosed=NO;
        NSMenu *bar=[NSMenu new];NSMenuItem *item=[bar addItemWithTitle:@"" action:nil keyEquivalent:@""];
        item.submenu=[NSMenu new];
        NSMenuItem *quit=[item.submenu addItemWithTitle:[@"Quit " stringByAppendingString:window.title] action:@selector(performClose:) keyEquivalent:@"q"];quit.target=window;
        item=[bar addItemWithTitle:@"Edit" action:nil keyEquivalent:@""];item.submenu=[[NSMenu alloc]initWithTitle:@"Edit"];
        [item.submenu addItemWithTitle:@"Cut" action:@selector(cut:) keyEquivalent:@"x"];
        [item.submenu addItemWithTitle:@"Copy" action:@selector(copy:) keyEquivalent:@"c"];
        [item.submenu addItemWithTitle:@"Paste" action:@selector(paste:) keyEquivalent:@"v"];
        [item.submenu addItemWithTitle:@"Select All" action:@selector(selectAll:) keyEquivalent:@"a"];NSApp.mainMenu=bar;
        NSTextField *title=label(window.title,25,YES);title.frame=NSMakeRect(24,height-52,665,34);[window.contentView addSubview:title];
        state=label(@"Checking…",14,YES);state.textColor=NSColor.systemTealColor;state.frame=NSMakeRect(24,height-80,665,22);[window.contentView addSubview:state];
        url=label(@"",13,NO);url.selectable=YES;url.frame=NSMakeRect(24,height-104,665,20);[window.contentView addSubview:url];
        tabs=[[NSTabView alloc]initWithFrame:NSMakeRect(17,166,680,height-283)];[window.contentView addSubview:tabs];
        layout(agent,h,uuid,port);[tabs selectTabViewItemAtIndex:0];
        NSScrollView *scroll=[[NSScrollView alloc]initWithFrame:NSMakeRect(24,20,666,138)];
        scroll.hasVerticalScroller=YES;
        output=[[NSTextView alloc]initWithFrame:NSMakeRect(0,0,642,130)];output.editable=NO;output.selectable=YES;
        output.font=[NSFont systemFontOfSize:13];output.textContainerInset=NSMakeSize(8,8);
        output.autoresizingMask=NSViewWidthSizable;scroll.documentView=output;
        [window.contentView addSubview:scroll];
        [window center];[window makeKeyAndOrderFront:nil];[NSApp activateIgnoringOtherApps:YES];
        [NSTimer scheduledTimerWithTimeInterval:.25 target:controller selector:@selector(tick:) userInfo:nil repeats:YES];
        [NSApp run];
    }
}
