import unittest
from unittest.mock import Mock
from admin_menu import AdminMenu
class MenuTests(unittest.TestCase):
    def setUp(self):
        self.c=Mock();self.c.owner='12345';self.c.full.side_effect=lambda uid:str(uid)=='12345';self.c.overview.return_value={'runtime':{'ok':True,'online':3,'capacity':80},'settings':{'rate':1,'access':'passes'},'owner':True};self.m=AdminMenu(self.c)
    def pick(self,markup,caption):return next(b['callback_data'] for row in markup['inline_keyboard'] for b in row if caption in b['text'])
    def test_admin_confirmation_replay(self):
        _,a=self.m.home(12345);_,b=self.m.dispatch(12345,self.pick(a,'Сервер'));_,c=self.m.dispatch(12345,self.pick(b,'Остановить'));self.c.execute.assert_not_called();token=self.pick(c,'Подтвердить');self.m.dispatch(12345,token);self.c.execute.assert_called_once_with(12345,'off',['confirm']);
        with self.assertRaises(ValueError):self.m.dispatch(12345,token)
    def test_private_permission_and_stale_menu(self):
        _,a=self.m.home(12345);token=self.pick(a,'Сервер');self.m.home(12345)
        with self.assertRaises(ValueError):self.m.dispatch(12345,token)
        with self.assertRaises(ValueError):self.m.dispatch(11111,token)
        self.c.execute.assert_not_called()
    def test_rate(self):
        _,a=self.m.home(12345);_,b=self.m.dispatch(12345,self.pick(a,'Настройки'));self.m.dispatch(12345,self.pick(b,'×3'));self.c.execute.assert_called_once_with(12345,'rate',['3'])
    def test_owner_can_confirm_controller_without_a_game_link(self):
        self.c.store.connect.return_value.execute.return_value.fetchall.return_value = []
        _, home = self.m.home(12345)
        _, controllers = self.m.dispatch(12345, self.pick(home, 'Управляющие'))
        enter_id = self.pick(controllers, 'По Telegram ID')
        with self.assertRaises(ValueError):
            self.m.dispatch(11111, enter_id)
        self.m.dispatch(12345, enter_id)
        _, account = self.m.reply(12345, '22222')
        _, confirm = self.m.dispatch(12345, self.pick(account, 'Назначить'))
        self.c.execute.assert_not_called()
        self.m.dispatch(12345, self.pick(confirm, 'Подтвердить'))
        self.c.execute.assert_called_once_with(12345, 'controller', ['22222', 'confirm'])
if __name__=='__main__':unittest.main()
